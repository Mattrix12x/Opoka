// The page's side of the package `page`: it loads a module that `opc build --shared --target wasm64-none` has made, and gives it
// pictures, sound, keys and a place to keep things.
//   host(bytes of the module, a canvas)
"use strict";

// What can be pressed, in the order of `page.input.Key`.
const KEYS = ["KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK", "KeyL", "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT", "KeyU", "KeyV", "KeyW", "KeyX", "KeyY", "KeyZ", "Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Space", "Enter", "Escape", "Tab", "Backspace", "ShiftLeft", "ControlLeft", "AltLeft", "Mouse0", "Mouse1", "Mouse2", "Pad0", "Pad1", "Pad2", "Pad3", "Pad4", "Pad5", "Pad6", "Pad7", "Pad8", "Pad9", "Pad10", "Pad11", "Pad12", "Pad13", "Pad14", "Pad15"];

async function host(bytes, canvas, fail) {
    const gl = canvas.getContext("webgl2", { alpha: false, antialias: true, powerPreference: "high-performance" });
    if (!gl) return fail("This needs WebGL 2, and the browser does not have it.");
    let memory, exports, ended = false;
    const words = new TextDecoder(), letters = new TextEncoder();
    // Addresses and sizes are of the type BigInt. A view never reaches out of the memory: the browser refuses that.
    const bytesAt = (at, size) => new Uint8Array(memory.buffer, Number(at), Number(size));
    const floatsAt = (at, count) => new Float32Array(memory.buffer, Number(at), Number(count));
    const text = (at, size) => words.decode(bytesAt(at, size));
    class Ended extends Error {}
    const end = (what) => { ended = true; stopSound(); fail(what); throw new Ended(what); };

    // Everything that the program knows by a number. 0 is nothing.
    const shaders = [null], meshes = [null], textures = [null], targets = [null], sounds = [null];
    const add = (list, x) => list.push(x) - 1;
    const known = (list, i, what) => list[i] ?? end(`there is no ${what} ${i}`);

    let audio = null, voices = new Map(), lastVoice = 0;
    const stopSound = () => { if (audio) { audio.close(); audio = null; } };
    const sounding = () => audio ??= new AudioContext({ latencyHint: "interactive" });
    const wake = () => { if (!ended && sounding().state === "suspended") audio.resume(); };

    let start = performance.now(), captured = false;
    const env = {
        page_log: (at, size) => console.log(text(at, size)),
        page_end: (what, whatSize, place, placeSize) => end(`${text(what, whatSize)}\n${text(place, placeSize)}`),
        page_width: () => canvas.width,
        page_height: () => canvas.height,
        page_time: () => (performance.now() - start) / 1000,
        page_seed: () => crypto.getRandomValues(new BigInt64Array(1))[0],
        page_capture: (on) => {
            captured = on !== 0;
            if (!captured && document.pointerLockElement) document.exitPointerLock();
        },
        page_grow: (size) => {
            try { return memory.grow(size / 65536n) * 65536n; } catch { return 0n; }
        },
        page_full: (on) => {
            if (on && !document.fullscreenElement) document.documentElement.requestFullscreen?.()?.catch(() => {});
            if (!on && document.fullscreenElement) document.exitFullscreen?.()?.catch(() => {});
        },
        page_close: () => {},
        page_save: (name, nameSize, at, size) => {
            try {
                let all = "";
                for (const b of bytesAt(at, size)) all += String.fromCharCode(b);
                localStorage.setItem(text(name, nameSize), btoa(all));
                return 1;
            } catch { return 0; }
        },
        page_saved: (name, nameSize) => BigInt(kept(text(name, nameSize))?.length ?? -1),
        page_load: (name, nameSize, at, size) => {
            const all = kept(text(name, nameSize)) ?? "", to = bytesAt(at, size);
            for (let i = 0; i < to.length; i++) to[i] = all.charCodeAt(i);
        },

        page_shader: (vertex, vertexSize, fragment, fragmentSize) => {
            const program = gl.createProgram();
            for (const [kind, source] of [[gl.VERTEX_SHADER, text(vertex, vertexSize)], [gl.FRAGMENT_SHADER, text(fragment, fragmentSize)]]) {
                const shader = gl.createShader(kind);
                gl.shaderSource(shader, "#version 300 es\nprecision highp float;\nprecision highp int;\n#line 1\n" + source);
                gl.compileShader(shader);
                if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS) && !gl.isContextLost()) end(`a shader has a mistake: ${gl.getShaderInfoLog(shader)}`);
                gl.attachShader(program, shader);
            }
            gl.linkProgram(program);
            if (!gl.getProgramParameter(program, gl.LINK_STATUS) && !gl.isContextLost()) end(`the shaders do not fit: ${gl.getProgramInfoLog(program)}`);
            return add(shaders, { program, places: new Map() });
        },
        page_number: (shader, name, nameSize, at, count) => {
            const where = place(shader, text(name, nameSize)), v = floatsAt(at, count);
            if (v.length === 1) gl.uniform1fv(where, v);
            else if (v.length === 2) gl.uniform2fv(where, v);
            else if (v.length === 3) gl.uniform3fv(where, v);
            else if (v.length === 16) gl.uniformMatrix4fv(where, false, v);
            else gl.uniform4fv(where, v);
        },
        page_sampler: (shader, name, nameSize, unit, texture) => {
            gl.uniform1i(place(shader, text(name, nameSize)), unit);
            gl.activeTexture(gl.TEXTURE0 + unit);
            gl.bindTexture(gl.TEXTURE_2D, known(textures, texture, "texture").it);
        },
        page_mesh: (parts, partsSize, each, eachSize) => {
            const array = gl.createVertexArray(), buffers = [gl.createBuffer(), gl.createBuffer()];
            gl.bindVertexArray(array);
            let place = 0;
            [text(parts, partsSize), text(each, eachSize)].forEach((form, i) => {
                const sizes = [...form].map(Number), all = sizes.reduce((a, b) => a + b, 0);
                gl.bindBuffer(gl.ARRAY_BUFFER, buffers[i]);
                let at = 0;
                for (const size of sizes) {
                    gl.enableVertexAttribArray(place);
                    gl.vertexAttribPointer(place, size, gl.FLOAT, false, 4 * all, at);
                    gl.vertexAttribDivisor(place++, i);
                    at += 4 * size;
                }
            });
            return add(meshes, { array, buffers });
        },
        page_fill: (mesh, each, at, count) => {
            gl.bindBuffer(gl.ARRAY_BUFFER, known(meshes, mesh, "mesh").buffers[each]);
            gl.bufferData(gl.ARRAY_BUFFER, floatsAt(at, count), gl.DYNAMIC_DRAW);
        },
        page_texture: (width, height, kind, smooth, repeats) => {
            const it = gl.createTexture();
            const form = [[gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE], [gl.R8, gl.RED, gl.UNSIGNED_BYTE], [light, gl.RGBA, light === gl.RGBA8 ? gl.UNSIGNED_BYTE : gl.HALF_FLOAT], [gl.DEPTH_COMPONENT24, gl.DEPTH_COMPONENT, gl.UNSIGNED_INT]][kind];
            gl.bindTexture(gl.TEXTURE_2D, it);
            gl.texImage2D(gl.TEXTURE_2D, 0, form[0], width, height, 0, form[1], form[2], null);
            const near = smooth && kind !== 3 ? gl.LINEAR : gl.NEAREST, edge = repeats ? gl.REPEAT : gl.CLAMP_TO_EDGE;
            for (const [what, how] of [[gl.TEXTURE_MIN_FILTER, near], [gl.TEXTURE_MAG_FILTER, near], [gl.TEXTURE_WRAP_S, edge], [gl.TEXTURE_WRAP_T, edge]]) gl.texParameteri(gl.TEXTURE_2D, what, how);
            return add(textures, { it, width, height, form, kind });
        },
        page_paint: (texture, x, y, width, height, at, size) => {
            const t = known(textures, texture, "texture");
            if (width * height * (t.kind === 1 ? 1 : 4) > Number(size)) end("a texture gets fewer bytes than it has points");
            gl.bindTexture(gl.TEXTURE_2D, t.it);
            gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
            gl.texSubImage2D(gl.TEXTURE_2D, 0, x, y, width, height, t.form[1], t.form[2], bytesAt(at, size));
        },
        page_target: (texture, depth) => {
            const t = known(textures, texture, "texture"), it = gl.createFramebuffer();
            gl.bindFramebuffer(gl.FRAMEBUFFER, it);
            gl.framebufferTexture2D(gl.FRAMEBUFFER, t.kind === 3 ? gl.DEPTH_ATTACHMENT : gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t.it, 0);
            if (depth && t.kind !== 3) {
                const d = gl.createRenderbuffer();
                gl.bindRenderbuffer(gl.RENDERBUFFER, d);
                gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH_COMPONENT24, t.width, t.height);
                gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, d);
            }
            if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE && !gl.isContextLost()) end("this browser cannot draw to such a texture");
            return add(targets, { it, width: t.width, height: t.height });
        },
        page_draw_to: (target) => {
            const t = target === 0 ? { it: null, width: canvas.width, height: canvas.height } : known(targets, target, "target");
            gl.bindFramebuffer(gl.FRAMEBUFFER, t.it);
            gl.viewport(0, 0, t.width, t.height);
        },
        page_clear: (red, green, blue, alpha) => {
            gl.depthMask(true);
            gl.clearColor(red, green, blue, alpha);
            gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
        },
        page_rules: (depth, blend, front) => {
            (depth ? gl.enable : gl.disable).call(gl, gl.DEPTH_TEST);
            (blend ? gl.enable : gl.disable).call(gl, gl.BLEND);
            (front ? gl.enable : gl.disable).call(gl, gl.CULL_FACE);
            // What lets something shine through does not hide what is drawn later.
            gl.depthMask(blend === 0);
            gl.blendFunc(gl.SRC_ALPHA, blend === 2 ? gl.ONE : gl.ONE_MINUS_SRC_ALPHA);
        },
        page_draw: (mesh, shader, first, count, times) => {
            gl.useProgram(known(shaders, shader, "shader").program);
            gl.bindVertexArray(known(meshes, mesh, "mesh").array);
            gl.drawArraysInstanced(gl.TRIANGLES, first, count, times);
        },

        page_sound: (at, count, channels, rate) => {
            const all = floatsAt(at, count), length = Math.floor(all.length / channels), it = new AudioBuffer({ length, numberOfChannels: channels, sampleRate: rate });
            for (let c = 0; c < channels; c++) {
                const to = it.getChannelData(c);
                for (let i = 0; i < length; i++) to[i] = all[i * channels + c];
            }
            return add(sounds, it);
        },
        page_play: (sound, volume, side, speed, repeats) => {
            const buffer = known(sounds, sound, "sound"), a = sounding();
            // What a silent browser cannot play now, it does not play later all at once.
            if (a.state !== "running" && !repeats) return 0;
            const source = new AudioBufferSourceNode(a, { buffer, playbackRate: speed, loop: repeats !== 0 }), gain = new GainNode(a, { gain: volume }), pan = new StereoPannerNode(a, { pan: Math.max(-1, Math.min(1, side)) });
            source.connect(gain).connect(pan).connect(a.destination);
            const id = ++lastVoice;
            voices.set(id, { source, gain, pan });
            source.onended = () => voices.delete(id);
            source.start();
            return id;
        },
        page_voice: (voice, volume, side, speed, seconds) => {
            const v = voices.get(voice);
            if (!v) return;
            const reach = (what, value) => what.setTargetAtTime(value, audio.currentTime, Math.max(0.001, seconds / 3));
            reach(v.gain.gain, volume);
            reach(v.pan.pan, Math.max(-1, Math.min(1, side)));
            reach(v.source.playbackRate, speed);
        },
        page_stop: (voice, seconds) => {
            const v = voices.get(voice);
            if (!v) return;
            v.gain.gain.setTargetAtTime(0, audio.currentTime, Math.max(0.001, seconds / 4));
            v.source.stop(audio.currentTime + seconds);
        },
    };
    const light = gl.getExtension("EXT_color_buffer_float") || gl.getExtension("EXT_color_buffer_half_float") ? gl.RGBA16F : gl.RGBA8;
    const kept = (name) => {
        try { const all = localStorage.getItem(name); return all === null ? null : atob(all); } catch { return null; }
    };
    const place = (shader, name) => {
        const s = known(shaders, shader, "shader");
        gl.useProgram(s.program);
        if (!s.places.has(name)) s.places.set(name, gl.getUniformLocation(s.program, name));
        return s.places.get(name);
    };
    // Whatever goes wrong ends the program, and the page says so.
    const call = (f, ...values) => {
        if (ended) return;
        try { f(...values); } catch (e) {
            if (e instanceof Ended) return;
            console.error(e);
            ended = true;
            stopSound();
            fail(String(e.message ?? e));
        }
    };

    const fit = () => {
        const scale = Math.min(window.devicePixelRatio || 1, 2), box = canvas.getBoundingClientRect();
        const width = Math.max(1, Math.round(box.width * scale)), height = Math.max(1, Math.round(box.height * scale));
        if (canvas.width !== width || canvas.height !== height) { canvas.width = width; canvas.height = height; }
    };
    fit();
    let instance;
    try {
        ({ instance } = await WebAssembly.instantiate(bytes, { env }));
    } catch (e) {
        console.error(e);
        return fail("This browser cannot run the program: it needs WebAssembly with 64-bit addresses. Chrome and Edge have it since version 133 and Firefox since 134. Safari does not have it yet.");
    }
    exports = instance.exports;
    memory = exports.memory;

    // Keys, the mouse and a gamepad.
    const down = new Set();
    const press = (name, on) => {
        const number = KEYS.indexOf(name);
        if (number < 0 || down.has(name) === on) return;
        on ? down.add(name) : down.delete(name);
        call(exports.page_event, 0, number, on ? 1 : 0, 0);
    };
    const same = { ShiftRight: "ShiftLeft", ControlRight: "ControlLeft", AltRight: "AltLeft", NumpadEnter: "Enter" };
    addEventListener("keydown", (e) => {
        const name = same[e.code] ?? e.code;
        wake();
        if (KEYS.includes(name) && !e.metaKey && !(e.ctrlKey && name !== "ControlLeft")) e.preventDefault();
        if (e.repeat && KEYS.includes(name)) call(exports.page_event, 6, KEYS.indexOf(name), 0, 0);
        if (!e.repeat) press(name, true);
        // AltGr is Control and Alt on Windows, and makes characters.
        if ([...e.key].length === 1) {
            if (!(e.ctrlKey || e.metaKey) || e.getModifierState("AltGraph")) typed(e.key);
        } else if (e.key === "Enter") typed("\n");
    });
    const typed = (text) => { for (const c of text) if (c >= " " || c === "\n" || c === "\t") call(exports.page_event, 5, c.codePointAt(0), 0, 0); };
    addEventListener("paste", (e) => { e.preventDefault(); typed((e.clipboardData?.getData("text") ?? "").replaceAll("\r", "")); });
    addEventListener("keyup", (e) => press(same[e.code] ?? e.code, false));
    const let_go = () => { for (const name of [...down]) press(name, false); };
    addEventListener("blur", let_go);
    canvas.addEventListener("contextmenu", (e) => e.preventDefault());
    canvas.addEventListener("pointerdown", (e) => {
        wake();
        canvas.focus();
        if (captured && !document.pointerLockElement) canvas.requestPointerLock()?.catch?.(() => {});
        moved(e);
        press(`Mouse${e.button}`, true);
    });
    addEventListener("pointerup", (e) => press(`Mouse${e.button}`, false));
    const moved = (e) => {
        const box = canvas.getBoundingClientRect(), scale = canvas.width / box.width;
        call(exports.page_event, 1, 0, (e.clientX - box.left) * scale, (e.clientY - box.top) * scale);
        call(exports.page_event, 2, 0, e.movementX || 0, e.movementY || 0);
    };
    addEventListener("pointermove", moved);
    canvas.addEventListener("wheel", (e) => { e.preventDefault(); call(exports.page_event, 3, 0, e.deltaY * [1, 16, 400][e.deltaMode] / 100, 0); }, { passive: false });
    const axes = [0, 0, 0, 0];
    const gamepad = () => {
        const pad = [...(navigator.getGamepads?.() ?? [])].find((p) => p && p.mapping === "standard");
        for (let i = 0; i < 4; i++) {
            const x = pad?.axes[i] ?? 0, now = Math.abs(x) < 0.12 ? 0 : x;
            if (now !== axes[i]) call(exports.page_event, 4, i, axes[i] = now, 0);
        }
        for (let i = 0; i < 16; i++) press(`Pad${i}`, pad?.buttons[i]?.pressed ?? false);
    };
    canvas.addEventListener("webglcontextlost", (e) => { e.preventDefault(); if (!ended) { ended = true; stopSound(); fail("The graphics card has forgotten everything. Load the page again."); } });

    start = performance.now();
    call(exports.start);
    let before = performance.now();
    const next = (now) => {
        if (ended) return;
        fit();
        gamepad();
        const seconds = Math.min(0.1, Math.max(0, (now - before) / 1000));
        before = now;
        call(exports.frame, seconds);
        call(exports.page_done);
        requestAnimationFrame(next);
    };
    requestAnimationFrame(next);
}
