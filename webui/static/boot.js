const welcome = document.querySelector("#welcome");
const form = document.querySelector("#login");
const status = form.querySelector("output");
const input = form.querySelector("input");
const button = form.querySelector("button");
let zh = navigator.language.startsWith("zh");
form.querySelector("#endpoint").textContent = location.host;
function language(chinese) {
    zh = chinese;
    document.documentElement.lang = zh ? "zh" : "en";
    form.querySelector("h1").textContent = zh ? "登录" : "Sign in";
    form.querySelector("label span").textContent = zh ? "API 令牌" : "API token";
    button.textContent = zh ? "连接" : "Connect";
}
language(zh);
if (zh) status.textContent = "正在加载 WebUI…";

// Keep native paste, password masking and mobile keyboard support on the entry page.
function login(message) {
    startup.abort();
    welcome.hidden = false;
    status.textContent = message;
    button.disabled = input.disabled = false;
    return new Promise(resolve => {
        form.onsubmit = event => {
            event.preventDefault();
            form.onsubmit = null;
            button.disabled = input.disabled = true;
            status.textContent = zh ? "正在连接…" : "Connecting…";
            resolve(input.value);
            input.value = "";
        };
    });
}

function connected() {
    welcome.hidden = true;
    document.querySelector("canvas").focus();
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

function failed(reason) {
    welcome.hidden = false;
    form.onsubmit = null;
    button.disabled = input.disabled = true;
    input.value = "";
    status.textContent = (zh ? "初始化失败 · " : "Initialization failed · ") + (reason?.message || reason);
}

const startup = new AbortController();
try {
    if (!isSecureContext || !await navigator.gpu?.requestAdapter()) {
        throw new Error(zh ? "请使用支持 WebGPU 的浏览器打开本机地址。" :
            "Open the loopback address in a browser with WebGPU enabled.");
    }
    const files = await import("./files.js");
    window.kurumi = { login, connected, displayChanged, language, ...files };
    const { default: init } = await import("./pkg-web/kurumi_webui.js");
    window.addEventListener("unhandledrejection", event => failed(event.reason), { signal: startup.signal });
    window.addEventListener("error", event => {
        if (!startup.signal.aborted || event.error instanceof WebAssembly.RuntimeError) {
            failed(event.error);
        }
    });
    await init();
} catch (error) {
    failed(error);
}
