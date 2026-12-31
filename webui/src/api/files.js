/*
 * Copyright (C) 2026 Tools-cx-app
 * SPDX-License-Identifier: GPL-v3-only
 */

// Native pickers and byte streams stay outside the WebAssembly heap.
const dialog = document.createElement("dialog");
const form = document.createElement("form");
dialog.append(form);
const label = (en, zh) => document.documentElement.lang === "zh" ? zh : en;

function element(tag, text) {
    const node = document.createElement(tag);
    node.textContent = text;
    return node;
}

function panel(title) {
    if (!dialog.isConnected) document.body.append(dialog);
    dialog.oncancel = null;
    form.onsubmit = event => event.preventDefault();
    const cancel = element("button", label("Cancel", "取消"));
    cancel.type = "button";
    cancel.onclick = () => dialog.close();
    const footer = document.createElement("footer");
    footer.append(cancel);
    const fields = document.createElement("div");
    const output = document.createElement("output");
    form.replaceChildren(element("h2", title), fields, output, footer);
    if (!dialog.open) dialog.showModal();
    return { fields, output, footer };
}

function submitting() {
    dialog.oncancel = event => event.preventDefault();
    for (const button of form.querySelectorAll("button")) button.disabled = true;
    form.querySelector("output").textContent = label("Preparing…", "正在准备…");
}

export function finish() {
    form.onsubmit = null;
    dialog.oncancel = null;
    dialog.onclose = null;
    dialog.close();
    dialog.remove();
    form.replaceChildren();
}

export function choose(operation, target, manifest, signal) {
    const titles = {
        backup: label("Back up", "备份"), export: label("Export", "导出"),
        install: label("Install rootfs", "安装 rootfs"), import: label("Import package", "导入容器包"),
    };
    const title = titles[operation];
    const { fields, output, footer } = panel(title + " " + target);
    const inspect = operation === "import" && !manifest;
    const submit = element("button", inspect ? label("Inspect", "检查") : title);
    footer.append(submit);
    function field(title, type = "text") {
        const wrapper = element("label", title);
        const input = document.createElement(type === "select" ? "select" : "input");
        if (type !== "select") input.type = type;
        input.required = true;
        wrapper.append(input);
        fields.append(wrapper);
        return input;
    }
    let file, name, size, force, format;
    const aliases = new Map();
    if (operation === "install" || inspect) {
        file = field(inspect ? ".kurumidroid" : label("Rootfs archive", "Rootfs 归档"), "file");
    }
    if (operation === "install" || manifest) {
        name = field(label("Container name", "容器名称"));
        name.maxLength = 128;
        name.pattern = "[a-zA-Z0-9._\\-]+";
        size = field(label("Image size in MiB (blank for directory)", "镜像大小 MiB（目录模式留空）"), "number");
        size.required = false;
        size.min = 1;
        size.max = Math.floor(Number.MAX_SAFE_INTEGER / 1048576);
        if (manifest) {
            const info = JSON.parse(manifest);
            name.value = info.name;
            for (const key of info.external_paths) {
                aliases.set(key, field(key + label(" · approved alias", " · 预设别名")));
            }
            output.textContent = "v" + info.version + " · SHA256 " + info.rootfs_sha256;
        } else {
            force = field(label("Overwrite existing rootfs", "覆盖已有 rootfs"), "checkbox");
            force.required = false;
        }
    }
    if (operation === "backup") {
        format = field(label("Archive format", "归档格式"), "select");
        for (const value of ["zst", "xz", "tar", "zip"]) format.add(new Option(value, value));
    }
    if (operation === "export") fields.append(element("p", label("Configuration + rootfs", "配置与 rootfs") + " · .kurumidroid"));
    return new Promise(resolve => {
        dialog.onclose = () => resolve(null);
        form.onsubmit = event => {
            event.preventDefault();
            if (signal.aborted || submit.disabled) return;
            if ([".", ".."].includes(name?.value)) {
                output.textContent = label("Invalid container name", "容器名称无效");
                return;
            }
            if (force?.checked && !confirm(label("Overwrite rootfs for ", "确认覆盖容器的 rootfs · ") + name.value + "?")) return;
            const body = {
                format: format?.value,
                force: force?.checked,
                size_bytes: size?.value ? Number(size.value) * 1048576 : undefined,
                name: manifest ? name.value : undefined,
                mappings: manifest ? Object.fromEntries([...aliases].map(([key, input]) => [key, input.value])) : undefined,
            };
            submitting();
            fields.inert = true;
            resolve([name?.value ?? target, JSON.stringify(body), file?.files[0]]);
        };
    });
}

export function upload(file, authorization, signal) {
    const { output } = panel(label("Uploading", "正在上传"));
    return new Promise((resolve, reject) => {
        const xhr = new XMLHttpRequest();
        xhr.open("POST", "/api/v1/files");
        xhr.setRequestHeader("Authorization", authorization);
        xhr.responseType = "json";
        xhr.timeout = 3600000;
        xhr.upload.onprogress = event => {
            if (event.lengthComputable) output.textContent = Math.floor(event.loaded / event.total * 100) + "%";
        };
        xhr.onload = () => {
            if (xhr.status === 201 && xhr.response?.data?.file_id) {
                submitting();
                resolve(xhr.response.data.file_id);
            } else {
                reject(xhr.status === 401 ? "UNAUTHORIZED" : xhr.response?.error?.code || "FAILED");
            }
        };
        xhr.onerror = () => reject("NETWORK");
        xhr.ontimeout = () => reject("TIMEOUT");
        xhr.onabort = () => reject("CANCELLED");
        dialog.onclose = () => xhr.abort();
        signal.addEventListener("abort", () => xhr.abort(), { once: true });
        xhr.send(file);
    });
}

export async function save(response, name, signal) {
    const { footer, output } = panel(name);
    const save = element("button", label("Save", "保存"));
    footer.append(save);
    const controller = new AbortController();
    signal.addEventListener("abort", () => controller.abort(), { once: true });
    const destination = await new Promise((resolve, reject) => {
        dialog.onclose = () => {
            controller.abort();
            reject("CANCELLED");
        };
        form.onsubmit = async event => {
            event.preventDefault();
            save.disabled = true;
            try {
                const handle = await window.showSaveFilePicker?.({ suggestedName: name });
                resolve(handle);
            } catch (error) {
                reject(error.name === "AbortError" ? "CANCELLED" : "FAILED");
            }
        };
    });
    output.textContent = label("Downloading…", "正在下载…");
    if (destination) {
        const writable = await destination.createWritable();
        try {
            await response.body.pipeTo(writable, { signal: controller.signal });
        } catch (error) {
            throw controller.signal.aborted ? "CANCELLED" : error;
        }
    } else {
        const link = document.createElement("a");
        link.download = name;
        const blob = await response.blob();
        if (controller.signal.aborted) throw "CANCELLED";
        link.href = URL.createObjectURL(blob);
        link.click();
        setTimeout(() => URL.revokeObjectURL(link.href), 60000);
    }
}
