use tessera_components::{
    md3::{
        button::button,
        lazy_list::{LazyListController, lazy_column},
        modifier::ModifierExt as _,
        scrollable::ScrollableController,
        text::text,
        theme::{MaterialTheme, TextStyle},
    },
    modifier::ModifierExt as _,
    row::row,
};
use tessera_foundation::{modifier::ModifierExt as _, shape_def::Shape};
use tessera_ui::{Dp, Modifier, key, launch, remember, tessera, use_context};

use crate::{
    api::{App, open},
    components::{gap, label, style, tr},
    state::{LogSource, Page},
};

#[tessera]
pub fn logs(app: App, source: LogSource) {
    let store = app.with(|s| s.store);
    let controller = remember(LazyListController::new);
    let follow = remember(|| true);
    let scroll = remember(ScrollableController::new);
    let mut options = vec![
        (LogSource::Daemon, tr("daemon")),
        (LogSource::Boot, tr("boot")),
    ];
    store.with(|s| {
        options.extend(
            s.containers
                .iter()
                .flatten()
                .map(|item| (LogSource::Container(item.name.clone()), item.name.clone())),
        )
    });
    row()
        .modifier(Modifier::new().fill_max_width().horizontal_scroll(scroll))
        .children(move || {
            button()
                .outlined()
                .on_click(move || follow.set(!follow.get()))
                .child(move || {
                    text(tr(if follow.get() { "pause" } else { "follow" }));
                });
            for (target, name) in &options {
                key(target, || {
                    let selected = source == *target;
                    let target = target.clone();
                    let name = name.clone();
                    gap(6.0);
                    button()
                        .tonal()
                        .selected(selected)
                        .on_click(move || open(app, Page::Logs(target.clone())))
                        .child(move || text(name.clone()));
                });
            }
        });
    gap(10.0);
    let (count, last) = store.with(|s| (s.logs.len(), s.logs.back().map(|line| line.id.clone())));
    if count == 0 {
        if store.with(|s| s.notice.is_none()) {
            label(tr("no-logs"));
        }
        return;
    }
    let following = follow.get();
    launch((last, following), async move {
        if following {
            controller.with_mut(|list| list.scroll_to_item(count - 1, Dp(0.0)));
        }
    });
    let colors = use_context::<MaterialTheme>().unwrap().get().color_scheme;
    lazy_column()
        .controller(controller)
        .modifier(
            Modifier::new()
                .fill_max_width()
                .weight(1.0)
                .background_with_shape(
                    colors.surface_container_lowest,
                    Shape::rounded_rectangle(Dp(16.0)),
                ),
        )
        .content_padding(Dp(14.0))
        .estimated_item_size(Dp(22.0))
        .items_with_key(
            count,
            move |i| store.with(|s| s.logs.get(i).map(|line| line.id.clone())),
            move |i| {
                if let Some(message) =
                    store.with(|s| s.logs.get(i).map(|line| line.message.clone()))
                {
                    text(message).style(TextStyle {
                        font_family: Some("Fira Mono"),
                        ..style(14.0, 500)
                    });
                }
            },
        );
}
