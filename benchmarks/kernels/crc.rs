//! CRC-32 of 200 MB with a table: bytes, shifts and an index that is always in range.

const fn table() -> [u32; 256] {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 == 1 { c >> 1 ^ 0xedb88320 } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

static TABLE: [u32; 256] = table();

fn crc(data: &[u8], start: u32) -> u32 {
    let mut c = !start;
    for b in data {
        c = TABLE[((c ^ *b as u32) & 255) as usize] ^ c >> 8;
    }
    !c
}

fn main() {
    let data: Vec<u8> = (0..1000000u32).map(|i| (i * 7 >> 3) as u8).collect();
    let mut c = 0;
    for _ in 0..200 {
        c = crc(&data, c);
    }
    println!("{c}");
}
