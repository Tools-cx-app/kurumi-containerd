/*
 * Copyright (C) 2026 Tools-cx-app
 * SPDX-License-Identifier: GPL-v3-only
 */

let styles;
function stylesheet() {
    return new Promise((resolve, reject) => {
        const link = document.createElement("link");
        link.rel = "stylesheet";
        link.href = "./xterm.css";
        link.onload = resolve;
        link.onerror = () => { styles = undefined; reject(new Error("xterm.css")); };
        document.head.append(link);
    });
}

// The browser owns keyboard/IME composition, terminal rendering and measurement.
// Session credentials and all HTTP requests stay in the WASM client.
export async function openTerminal(name, closeLabel, signal) {
    const [{ Terminal }, { FitAddon }] = await Promise.all([
        import("./xterm.mjs"), import("./addon-fit.mjs"), styles ??= stylesheet(),
    ]);
    signal.throwIfAborted();
    const dialog = document.createElement("dialog");
    dialog.className = "terminal";
    dialog.setAttribute("aria-label", name);
    const header = document.createElement("header");
    const title = document.createElement("strong");
    title.textContent = name;
    const close = document.createElement("button");
    close.textContent = closeLabel;
    close.onclick = () => dialog.close();
    header.append(title, close);
    const screen = document.createElement("div");
    screen.className = "screen";
    const keys = document.createElement("nav");
    dialog.append(header, screen, keys);
    document.body.append(dialog);
    const term = new Terminal({
        cursorBlink: true, scrollback: 3000, fontSize: 14,
        fontFamily: 'ui-monospace, "Fira Mono", monospace',
        theme: { background: "#0b1514", foreground: "#e6f4ef", cursor: "#82debe" },
    });
    const fit = new FitAddon();
    const observer = new ResizeObserver(() => fit.fit());
    const closed = new Promise(resolve => dialog.addEventListener("close", resolve, { once: true }));
    const viewport = window.visualViewport;
    const resize = () => {
        dialog.style.height = (viewport?.height ?? window.innerHeight) + "px";
        dialog.style.top = (viewport?.offsetTop ?? 0) + "px";
    };
    let wake;
    const queue = [];
    signal.addEventListener("abort", () => {
        viewport?.removeEventListener("resize", resize);
        viewport?.removeEventListener("scroll", resize);
        observer.disconnect();
        term.dispose();
        dialog.close();
        dialog.remove();
        wake?.();
    }, { once: true });
    viewport?.addEventListener("resize", resize);
    viewport?.addEventListener("scroll", resize);
    resize();
    dialog.showModal();
    term.loadAddon(fit);
    term.open(screen);
    fit.fit();
    term.focus();
    const size = () => JSON.stringify({ rows: term.rows, columns: term.cols });
    function enqueue(message) {
        // Coalesce only adjacent events. A resize must stay ordered with input.
        const last = queue.at(-1);
        if (last?.resize && message.resize) {
            last.resize = message.resize;
            return;
        }
        if (last?.write && message.write && last.write.length + message.write.length <= 8192) {
            last.write.push(...message.write);
            return;
        }
        if (queue.length >= 128) {
            dialog.close("overflow");
            return;
        }
        queue.push(message);
        wake?.();
        wake = undefined;
    }
    function send(bytes) {
        for (let offset = 0; offset < bytes.length; offset += 8192) {
            enqueue({ write: Array.from(bytes.subarray(offset, offset + 8192)) });
            if (!dialog.open) break;
        }
    }
    const encoder = new TextEncoder();
    let buffered = 0;
    term.onData(data => send(encoder.encode(data)));
    term.onBinary(data => send(Uint8Array.from(data, char => char.charCodeAt(0))));
    term.onResize(({ rows, cols }) => enqueue({ resize: { rows, columns: cols } }));
    observer.observe(screen);
    for (const [label, data] of [["Esc", "\x1b"], ["Tab", "\t"], ["Ctrl+C", "\x03"], ["Ctrl+D", "\x04"],
        ["←", "\x1b[D"], ["↑", "\x1b[A"], ["↓", "\x1b[B"], ["→", "\x1b[C"]]) {
        const button = document.createElement("button");
        button.textContent = label;
        button.onclick = () => { send(encoder.encode(data)); term.focus(); };
        keys.append(button);
    }
    return {
        size,
        async nextInput() {
            if (!queue.length) await new Promise(resolve => { wake = resolve; });
            return JSON.stringify(queue.shift());
        },
        async output(bytes) {
            // Let xterm batch small writes and bound queued output during a flood.
            buffered += bytes.length;
            if (buffered < 65536) {
                term.write(bytes);
                return;
            }
            await new Promise(resolve => term.write(bytes, resolve));
            buffered = 0;
        },
        exited(message) {
            title.textContent = name + " · " + message;
            term.options.disableStdin = true;
            keys.replaceChildren();
            observer.disconnect();
        },
        async closed() { await closed; return dialog.returnValue; },
    };
}
