/*
 * Copyright (C) 2026 Tools-cx-app
 * SPDX-License-Identifier: GPL-v3-only
 */

function language(zh) {
    document.documentElement.lang = zh ? "zh" : "en";
}

function displayChanged() {
    const controller = new AbortController();
    return new Promise(resolve => {
        for (const query of ["(max-width: 840px)", "(prefers-color-scheme: dark)"]) {
            matchMedia(query).addEventListener("change", () => {
                controller.abort();
                resolve();
            }, { signal: controller.signal });
        }
    });
}

const zh = navigator.language.startsWith("zh");
language(zh);
const status = document.createElement("output");
status.textContent = zh ? "正在加载 WebUI…" : "Loading WebUI…";
document.body.append(status);

function failed(reason) {
    status.textContent = (zh ? "初始化失败 · " : "Initialization failed · ") + (reason?.message || reason);
    document.body.replaceChildren(status);
}

try {
    if (!isSecureContext || !await navigator.gpu?.requestAdapter()) {
        throw new Error(zh ? "请使用支持 WebGPU 的浏览器打开本机地址。" :
            "Open the loopback address in a browser with WebGPU enabled.");
    }
    const [files, terminal, { default: init }] = await Promise.all([
        import("./files.js"), import("./terminal.js"), import("./pkg-web/kurumidroid_webui.js"),
    ]);
    window.kurumidroid = { displayChanged, language, ...files, ...terminal };
    window.addEventListener("error", event => {
        if (event.error instanceof WebAssembly.RuntimeError) failed(event.error);
    });
    await init();
    status.remove();
} catch (error) {
    failed(error);
}
