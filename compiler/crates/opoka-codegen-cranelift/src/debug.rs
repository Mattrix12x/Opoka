//! What a debugger and an unwinder need: where each function is, which line each instruction comes
//! from, and how to find the caller of a function (`.debug_info`, `.debug_line`, `.eh_frame`).

use cranelift_codegen::isa::unwind::UnwindInfo;
use cranelift_codegen::isa::TargetIsa;
use cranelift_module::FuncId;
use cranelift_object::object::write::{Object, Relocation as ObjectRelocation, StandardSection, SymbolId};
use cranelift_object::object::{RelocationEncoding, RelocationFlags, RelocationKind, SectionKind};
use cranelift_object::ObjectProduct;
use gimli::write::{
    Address, AttributeValue, CieId, DwarfUnit, EhFrame, EndianVec, FileId, FrameTable, LineProgram, LineString, Range, RangeList, RelocateWriter,
    Relocation, RelocationTarget, Sections, UnitEntryId,
};
use gimli::{constants, Encoding, Format, LineEncoding, RunTimeEndian, SectionId};
use opoka_lir::names::{Form, Part as TypePart, Shown, Variable};
use gimli::write::{Expression, Unit};
use gimli::Register;
use std::collections::BTreeMap;

/// A function as the debugger sees it.
pub(crate) struct Code {
    pub id: FuncId,
    pub name: String,
    pub size: u32,
    /// The file and the line of its declaration.
    pub declared: Option<(String, u32)>,
    /// From which offset on the code comes from which file, line and column.
    pub lines: Vec<(u32, String, u32, u32)>,
    /// Its variables, each with where its slot is from the frame pointer.
    pub variables: Vec<(Variable, i64)>,
}

#[derive(Default)]
pub(crate) struct Debug {
    pub code: Vec<Code>,
    frames: FrameTable,
    cie: Option<CieId>,
}

/// Bytes with the places in them that the linker fills in.
#[derive(Clone)]
struct Part {
    bytes: EndianVec<RunTimeEndian>,
    relocations: Vec<Relocation>,
}

impl Part {
    fn new() -> Part {
        Part { bytes: EndianVec::new(RunTimeEndian::Little), relocations: Vec::new() }
    }
}

impl RelocateWriter for Part {
    type Writer = EndianVec<RunTimeEndian>;

    fn writer(&self) -> &Self::Writer {
        &self.bytes
    }
    fn writer_mut(&mut self) -> &mut Self::Writer {
        &mut self.bytes
    }
    fn relocate(&mut self, r: Relocation) {
        self.relocations.push(r);
    }
}

impl Debug {
    pub fn add(&mut self, isa: &dyn TargetIsa, code: Code, unwind: Option<UnwindInfo>) {
        if let Some(UnwindInfo::SystemV(info)) = unwind {
            let cie = self.cie.or_else(|| {
                let mut cie = isa.create_systemv_cie()?;
                // Relative to where it stands, so that the loader has nothing to change in it.
                cie.fde_address_encoding = constants::DW_EH_PE_pcrel | constants::DW_EH_PE_sdata4;
                Some(self.frames.add_cie(cie))
            });
            self.cie = cie;
            if let Some(cie) = cie {
                self.frames.add_fde(cie, info.to_fde(Address::Symbol { symbol: self.code.len(), addend: 0 }));
            }
        }
        self.code.push(code);
    }

    /// Writes the sections into an object. `name` and `producer` say what was compiled and by what.
    pub fn finish(self, product: &mut ObjectProduct, name: &str, producer: &str, types: &[Shown], frame: Register) -> Result<(), String> {
        let symbols: Vec<SymbolId> = self.code.iter().map(|c| product.function_symbol(c.id)).collect();
        let wrong = |e: &dyn std::fmt::Display| format!("the debug information cannot be written: {e}");
        if self.cie.is_some() {
            let mut out = EhFrame(Part::new());
            self.frames.write_eh_frame(&mut out).map_err(|e| wrong(&e))?;
            let section = product.object.section_id(StandardSection::EhFrame);
            place(&mut product.object, section, out.0, &symbols, &BTreeMap::new())?;
        }
        let mut sections = Sections::new(Part::new());
        self.unit(name, producer, types, frame).write(&mut sections).map_err(|e| wrong(&e))?;
        // A section can refer to another one, so all exist before any is filled.
        let mut made = Vec::new();
        let _ = sections.for_each_mut(|id, part| -> Result<(), ()> {
            if !part.bytes.slice().is_empty() {
                let section = product.object.add_section(Vec::new(), id.name().as_bytes().to_vec(), SectionKind::Debug);
                made.push((id, section, std::mem::replace(part, Part::new())));
            }
            Ok(())
        });
        let of_section: BTreeMap<SectionId, SymbolId> = made.iter().map(|(id, section, _)| (*id, product.object.section_symbol(*section))).collect();
        for (_, section, part) in made {
            place(&mut product.object, section, part, &symbols, &of_section)?;
        }
        Ok(())
    }

    fn unit(&self, name: &str, producer: &str, types: &[Shown], frame: Register) -> DwarfUnit {
        let encoding = Encoding { format: Format::Dwarf32, version: 4, address_size: 8 };
        let mut dwarf = DwarfUnit::new(encoding);
        // Paths are as the compiler was given them, so a build does not depend on where it runs.
        let text = |s: &str| LineString::String(s.as_bytes().to_vec());
        let mut program = LineProgram::new(encoding, LineEncoding::default(), text("."), None, text(name), None);
        let dir = program.default_directory();
        let mut files: BTreeMap<String, FileId> = BTreeMap::new();
        let mut file = |program: &mut LineProgram, path: &str| *files.entry(path.to_string()).or_insert_with(|| program.add_file(text(path), dir, None));
        let root = dwarf.unit.root();
        let types = Types::add(&mut dwarf, types);
        let mut ranges = Vec::new();
        for (i, c) in self.code.iter().enumerate() {
            let start = Address::Symbol { symbol: i, addend: 0 };
            ranges.push(Range::StartLength { begin: start, length: c.size as u64 });
            let entry: UnitEntryId = dwarf.unit.add(root, constants::DW_TAG_subprogram);
            let shown = dwarf.strings.add(c.name.as_bytes());
            let entry = dwarf.unit.get_mut(entry);
            entry.set(constants::DW_AT_name, AttributeValue::StringRef(shown));
            entry.set(constants::DW_AT_low_pc, AttributeValue::Address(start));
            entry.set(constants::DW_AT_high_pc, AttributeValue::Udata(c.size as u64));
            if !c.variables.is_empty() {
                let mut at = Expression::new();
                at.op_reg(frame);
                entry.set(constants::DW_AT_frame_base, AttributeValue::Exprloc(at));
            }
            let id = entry.id();
            let Some((path, line)) = &c.declared else { continue };
            let f = file(&mut program, path);
            entry.set(constants::DW_AT_decl_file, AttributeValue::FileIndex(Some(f)));
            entry.set(constants::DW_AT_decl_line, AttributeValue::Udata(*line as u64));
            let mut rows = Vec::new();
            if c.lines.first().is_none_or(|l| l.0 > 0) {
                rows.push((0, f, *line, 1));
            }
            for (offset, path, line, column) in &c.lines {
                rows.push((*offset, file(&mut program, path), *line, *column));
            }
            program.begin_sequence(Some(start));
            for (offset, f, line, column) in rows {
                let r = program.row();
                (r.address_offset, r.file, r.line, r.column) = (offset as u64, f, line as u64, column as u64);
                program.generate_row();
            }
            program.end_sequence(c.size as u64);
            c.show_variables(&mut dwarf, id, i, f, &types);
        }
        dwarf.unit.line_program = program;
        let ranges = dwarf.unit.ranges.add(RangeList(ranges));
        let (name, producer) = (dwarf.strings.add(name), dwarf.strings.add(producer));
        let root = dwarf.unit.get_mut(root);
        root.set(constants::DW_AT_producer, AttributeValue::StringRef(producer));
        root.set(constants::DW_AT_name, AttributeValue::StringRef(name));
        // No number has been given to this language, and C is what every debugger can show.
        root.set(constants::DW_AT_language, AttributeValue::Language(constants::DW_LANG_C11));
        root.set(constants::DW_AT_low_pc, AttributeValue::Address(Address::Constant(0)));
        root.set(constants::DW_AT_ranges, AttributeValue::RangeListRef(ranges));
        root.set(constants::DW_AT_stmt_list, AttributeValue::LineProgramRef);
        dwarf
    }
}

/// Puts bytes into a section of an object.
fn place(
    object: &mut Object<'static>,
    section: cranelift_object::object::write::SectionId,
    part: Part,
    symbols: &[SymbolId],
    of_section: &BTreeMap<SectionId, SymbolId>,
) -> Result<(), String> {
    object.append_section_data(section, part.bytes.slice(), 8);
    for r in part.relocations {
        let symbol = match r.target {
            RelocationTarget::Symbol(i) => symbols[i],
            RelocationTarget::Section(id) => *of_section.get(&id).ok_or("a section of the debug information is missing")?,
        };
        let (kind, size) = match r.eh_pe {
            None => (RelocationKind::Absolute, r.size),
            Some(pe) => {
                let kind = if pe.application() == constants::DW_EH_PE_pcrel { RelocationKind::Relative } else { RelocationKind::Absolute };
                (kind, r.size)
            }
        };
        let flags = RelocationFlags::Generic { kind, encoding: RelocationEncoding::Generic, size: 8 * size };
        object.add_relocation(section, ObjectRelocation { offset: r.offset as u64, symbol, addend: r.addend, flags }).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Where each type is described.
struct Types(Vec<UnitEntryId>);

impl Types {
    fn add(dwarf: &mut DwarfUnit, all: &[Shown]) -> Types {
        let root = dwarf.unit.root();
        let tag = |f: &Form| match f {
            Form::Pointer(_) => constants::DW_TAG_pointer_type,
            Form::Parts(_) | Form::Choice(..) => constants::DW_TAG_structure_type,
            Form::Array(..) => constants::DW_TAG_array_type,
            _ => constants::DW_TAG_base_type,
        };
        // All are there before one refers to another.
        let ids = Types(all.iter().map(|t| dwarf.unit.add(root, tag(&t.form))).collect());
        for (t, id) in all.iter().zip(&ids.0) {
            ids.describe(dwarf, t, *id);
        }
        ids
    }

    fn describe(&self, dwarf: &mut DwarfUnit, t: &Shown, id: UnitEntryId) {
        if !t.name.is_empty() {
            let name = dwarf.strings.add(t.name.as_bytes());
            dwarf.unit.get_mut(id).set(constants::DW_AT_name, AttributeValue::StringRef(name));
        }
        dwarf.unit.get_mut(id).set(constants::DW_AT_byte_size, AttributeValue::Udata(t.size));
        let base = |dwarf: &mut DwarfUnit, e| dwarf.unit.get_mut(id).set(constants::DW_AT_encoding, AttributeValue::Encoding(e));
        match &t.form {
            Form::Bytes | Form::Unsigned => base(dwarf, constants::DW_ATE_unsigned),
            Form::Signed => base(dwarf, constants::DW_ATE_signed),
            Form::Bool => base(dwarf, constants::DW_ATE_boolean),
            Form::Char => base(dwarf, constants::DW_ATE_UTF),
            Form::Float => base(dwarf, constants::DW_ATE_float),
            Form::Pointer(to) => self.typed(dwarf, id, *to),
            Form::Array(of, count) => {
                self.typed(dwarf, id, *of);
                let range = dwarf.unit.add(id, constants::DW_TAG_subrange_type);
                dwarf.unit.get_mut(range).set(constants::DW_AT_count, AttributeValue::Udata(*count));
            }
            Form::Parts(parts) => self.members(dwarf, id, parts),
            Form::Choice(tag, variants) => {
                if *tag > 0 {
                    let root = dwarf.unit.root();
                    let names = dwarf.unit.add(root, constants::DW_TAG_enumeration_type);
                    dwarf.unit.get_mut(names).set(constants::DW_AT_byte_size, AttributeValue::Udata(*tag));
                    for (name, n, _) in variants {
                        let name = dwarf.strings.add(name.as_bytes());
                        let one = dwarf.unit.add(names, constants::DW_TAG_enumerator);
                        let one = dwarf.unit.get_mut(one);
                        one.set(constants::DW_AT_name, AttributeValue::StringRef(name));
                        one.set(constants::DW_AT_const_value, AttributeValue::Udata(*n as u64));
                    }
                    self.member(dwarf, id, "is", 0, names);
                }
                // A debugger shows all of them, and `is` says which one counts.
                for (name, _, parts) in variants.iter().filter(|v| !v.2.is_empty()) {
                    let of = dwarf.unit.add(id, constants::DW_TAG_structure_type);
                    dwarf.unit.get_mut(of).set(constants::DW_AT_byte_size, AttributeValue::Udata(t.size));
                    self.members(dwarf, of, parts);
                    self.member(dwarf, id, name, 0, of);
                }
            }
        }
    }
    fn typed(&self, dwarf: &mut DwarfUnit, id: UnitEntryId, of: u32) {
        dwarf.unit.get_mut(id).set(constants::DW_AT_type, AttributeValue::UnitRef(self.0[of as usize]));
    }
    fn members(&self, dwarf: &mut DwarfUnit, id: UnitEntryId, parts: &[TypePart]) {
        parts.iter().for_each(|(name, at, of)| self.member(dwarf, id, name, *at, self.0[*of as usize]));
    }
    fn member(&self, dwarf: &mut DwarfUnit, id: UnitEntryId, name: &str, at: u64, of: UnitEntryId) {
        let name = dwarf.strings.add(name.as_bytes());
        let m = dwarf.unit.add(id, constants::DW_TAG_member);
        let m = dwarf.unit.get_mut(m);
        m.set(constants::DW_AT_name, AttributeValue::StringRef(name));
        m.set(constants::DW_AT_data_member_location, AttributeValue::Udata(at));
        m.set(constants::DW_AT_type, AttributeValue::UnitRef(of));
    }
}

impl Code {
    /// Describes the variables. `symbol` is the function's own, and `file` the one that declares it.
    fn show_variables(&self, dwarf: &mut DwarfUnit, id: UnitEntryId, symbol: usize, file: FileId, types: &Types) {
        for (k, (v, offset)) in self.variables.iter().enumerate() {
            // Of several variables with one name, each counts for the lines from its own on, up to the next one.
            let next = self.variables[k + 1..].iter().find(|x| x.0.name == v.name).map(|x| x.0.line);
            let again = next.is_some() || self.variables[..k].iter().any(|x| x.0.name == v.name);
            let around = if again { self.lines_between(&mut dwarf.unit, id, symbol, v.line, next.unwrap_or(u32::MAX)) } else { id };
            let name = dwarf.strings.add(v.name.as_bytes());
            let entry = dwarf.unit.add(around, if v.parameter { constants::DW_TAG_formal_parameter } else { constants::DW_TAG_variable });
            let mut at = Expression::new();
            at.op_fbreg(*offset);
            if v.through {
                at.op_deref();
            }
            let entry = dwarf.unit.get_mut(entry);
            entry.set(constants::DW_AT_name, AttributeValue::StringRef(name));
            entry.set(constants::DW_AT_type, AttributeValue::UnitRef(types.0[v.ty as usize]));
            entry.set(constants::DW_AT_decl_file, AttributeValue::FileIndex(Some(file)));
            entry.set(constants::DW_AT_decl_line, AttributeValue::Udata(v.line as u64));
            entry.set(constants::DW_AT_location, AttributeValue::Exprloc(at));
        }
    }

    /// A block for the code that comes from some lines.
    fn lines_between(&self, unit: &mut Unit, id: UnitEntryId, symbol: usize, from: u32, to: u32) -> UnitEntryId {
        let ends = self.lines.iter().skip(1).map(|l| l.0).chain([self.size]);
        let ranges: Vec<Range> = self.lines.iter().zip(ends).filter(|(l, end)| (from..to).contains(&l.2) && *end > l.0).map(|(l, end)| Range::StartLength { begin: Address::Symbol { symbol, addend: l.0 as i64 }, length: (end - l.0) as u64 }).collect();
        let block = unit.add(id, constants::DW_TAG_lexical_block);
        let ranges = unit.ranges.add(RangeList(ranges));
        unit.get_mut(block).set(constants::DW_AT_ranges, AttributeValue::RangeListRef(ranges));
        block
    }
}
