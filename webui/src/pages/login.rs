use tessera_components::{
    alignment::{CrossAxisAlignment, MainAxisAlignment},
    column::column,
    image::image,
    md3::{
        button::button, modifier::ModifierExt as _, scrollable::ScrollableController, text::text,
        text_field::text_field, text_input::TextInputController, theme::MaterialTheme,
    },
    modifier::ModifierExt as _,
    row::row,
};
use tessera_foundation::{modifier::ModifierExt as _, shape_def::Shape};
use tessera_ui::{Asset, Dp, Modifier, launch, remember, tessera, use_context};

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

#[tessera]
fn credentials(app: App) {
    let store = app.with(|s| s.store);
    let editor = remember(|| TextInputController::new(Dp(16.0), Some(Dp(24.0))));
    let pending = remember(|| false);
    let has_token = remember(|| false);
    let connecting = pending.get();
    launch(connecting, async move {
        if connecting {
            let token = editor.with(TextInputController::text);
            editor.with_mut(|input| input.set_text(""));
            has_token.set(false);
            api::sign_in(app, &token).await;
            pending.set(false);
        }
    });
    let ready = !connecting && has_token.get();
    let submit = move || {
        if ready && !pending.get() {
            store.with_mut(|s| s.notice = None);
            pending.set(true);
        }
    };
    let notice = store.with(|s| s.notice);
    text_field()
        .outlined_secure()
        .controller(editor)
        .modifier(Modifier::new().fill_max_width())
        .enabled(!connecting)
        .label(tr("api-token"))
        .is_error(notice == Some("unauthorized"))
        .on_change(move |value| {
            has_token.set_if_changed(!value.trim().is_empty());
            value
        })
        .on_submit(submit);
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
        .enabled(ready)
        .on_click(submit)
        .child(move || text(tr(if connecting { "connecting" } else { "connect" })));
}
