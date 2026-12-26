// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use tessera_components::{
    alignment::{CrossAxisAlignment, MainAxisAlignment},
    column::column,
    image::image,
    md3::{
        button::button, modifier::ModifierExt as _, scrollable::ScrollableController, text::text,
        theme::MaterialTheme,
    },
    modifier::ModifierExt as _,
    row::row,
};
use tessera_foundation::{modifier::ModifierExt as _, shape_def::Shape};
use tessera_ui::{
    Asset, Dp, Modifier, State, WebPlatformViewFactory, launch, platform_view, remember, tessera,
    use_context,
};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{HtmlElement, HtmlInputElement, KeyboardEvent};

use crate::{
    api::{self, App},
    app::language_button,
    components::{gap, label, style, tr},
};

#[tessera]
pub fn login(app: App, mobile: bool) {
    let colors = use_context::<MaterialTheme>().unwrap().get().color_scheme;
    let scroll = remember(ScrollableController::new);
    column()
        .modifier(
            Modifier::new()
                .fill_max_size()
                .background(colors.surface_container)
                .padding_all(Dp(16.0)),
        )
        .main_axis_alignment(MainAxisAlignment::Center)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .children(move || {
            column()
                .modifier(
                    Modifier::new()
                        .width(Dp(440.0))
                        .vertical_scroll(scroll)
                        .background_with_shape(
                            colors.surface_container_lowest,
                            Shape::rounded_rectangle(Dp(28.0)),
                        )
                        .padding_all(Dp(if mobile { 22.0 } else { 36.0 })),
                )
                .children(move || {
                    row()
                        .modifier(Modifier::new().fill_max_width())
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .children(|| {
                            image()
                                .modifier(Modifier::new().size(Dp(36.0), Dp(36.0)))
                                .painter(Asset::embedded(
                                    "icon.svg",
                                    include_bytes!("../../icon.svg"),
                                ));
                            gap(12.0);
                            text("Kurumi Containerd")
                                .modifier(Modifier::new().weight(1.0))
                                .style(style(17.0, 650));
                            language_button();
                        });
                    gap(30.0);
                    text(tr("sign-in")).style(style(30.0, 600));
                    label(
                        web_sys::window()
                            .unwrap()
                            .location()
                            .host()
                            .unwrap_or_default(),
                    );
                    gap(24.0);
                    credentials(app);
                });
        });
}

struct TokenEditor {
    input: HtmlInputElement,
    on_input: Closure<dyn Fn()>,
    on_keydown: Closure<dyn Fn(KeyboardEvent)>,
}

impl TokenEditor {
    fn new(has_token: State<bool>, submit: impl Fn() + 'static) -> Self {
        let document = web_sys::window().unwrap().document().unwrap();
        let input: HtmlInputElement = document.create_element("input").unwrap().unchecked_into();
        input.set_type("password");
        input.set_autocomplete("off");
        input.set_spellcheck(false);
        input.set_attribute("autocapitalize", "off").unwrap();
        input.set_attribute("autocorrect", "off").unwrap();
        input.set_attribute("enterkeyhint", "go").unwrap();
        let field = input.clone();
        Self {
            input,
            on_input: Closure::new(move || {
                has_token.set_if_changed(!field.value().trim().is_empty());
            }),
            on_keydown: Closure::new(move |event: KeyboardEvent| {
                if event.key() == "Enter" && !event.is_composing() {
                    event.prevent_default();
                    submit();
                }
            }),
        }
    }

    fn take_token(&self) -> String {
        let token = self.input.value();
        self.input.set_value("");
        token
    }
}

// Let the browser focus the password input during the tap, before Tessera draws another frame.
#[derive(Clone)]
struct TokenField(State<TokenEditor>);

impl WebPlatformViewFactory for TokenField {
    fn create(&self) -> HtmlElement {
        self.0.with(|editor| {
            let input = &editor.input;
            input.set_oninput(Some(editor.on_input.as_ref().unchecked_ref()));
            input.set_onkeydown(Some(editor.on_keydown.as_ref().unchecked_ref()));
            input.clone().into()
        })
    }
}

#[tessera]
fn credentials(app: App) {
    let store = app.with(|s| s.store);
    let pending = remember(|| false);
    let has_token = remember(|| false);
    let submit = move || {
        if has_token.get() && !pending.get() {
            store.with_mut(|s| s.notice = None);
            pending.set(true);
        }
    };
    let editor = remember(|| TokenEditor::new(has_token, submit));
    let connecting = pending.get();
    launch(connecting, async move {
        if connecting {
            let token = editor.with(TokenEditor::take_token);
            has_token.set(false);
            api::sign_in(app, &token).await;
            pending.set(false);
        }
    });
    let notice = store.with(|s| s.notice);
    let invalid = notice == Some("unauthorized");
    let token_label = tr("api-token");
    editor.with(|editor| {
        let input = &editor.input;
        input.set_disabled(connecting);
        input.set_attribute("aria-label", &token_label).unwrap();
        input
            .set_attribute("aria-invalid", if invalid { "true" } else { "false" })
            .unwrap();
    });
    label(token_label);
    gap(6.0);
    platform_view(
        TokenField(editor),
        Modifier::new().fill_max_width().height(Dp(52.0)),
    );
    if let Some(message) = notice {
        gap(8.0);
        text(tr(message)).style(style(14.0, 500)).color(
            use_context::<MaterialTheme>()
                .unwrap()
                .get()
                .color_scheme
                .error,
        );
    }
    gap(22.0);
    button()
        .modifier(Modifier::new().fill_max_width())
        .enabled(!connecting && has_token.get())
        .on_click(submit)
        .child(move || text(tr(if connecting { "connecting" } else { "connect" })));
}
