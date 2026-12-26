// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use tessera_components::{
    alignment::CrossAxisAlignment,
    md3::{
        icon_button::icon_button,
        lazy_list::{LazyListController, lazy_column},
        material_icons::filled,
        tabs::{tab, tabs},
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
fn source_tabs(app: App, source: LogSource) {
    let mut sources = vec![LogSource::Daemon, LogSource::Boot];
    app.with(|s| s.store).with(|s| {
        sources.extend(
            s.containers
                .iter()
                .flatten()
                .map(|item| LogSource::Container(item.name.clone())),
        )
    });
    let selected = sources
        .iter()
        .position(|item| *item == source)
        .unwrap_or_else(|| {
            sources.push(source);
            sources.len() - 1
        });
    tabs(selected)
        .modifier(Modifier::new().weight(1.0))
        .scrollable(true)
        .edge_padding(Dp(0.0))
        .tab_padding(Dp(8.0))
        .content(move |row| {
            for (index, target) in sources.iter().enumerate() {
                key(target, || {
                    let name = match target {
                        LogSource::Daemon => tr("daemon"),
                        LogSource::Boot => tr("boot"),
                        LogSource::Container(name) => name.clone(),
                    };
                    let item = tab(row).label(name);
                    if index != selected {
                        let target = target.clone();
                        item.on_click(move || open(app, Page::Logs(target.clone())));
                    }
                });
            }
        });
}

#[tessera]
pub fn logs(app: App, source: LogSource) {
    let follow = remember(|| true);
    row()
        .modifier(Modifier::new().fill_max_width())
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .children(move || {
            source_tabs(app, source.clone());
            let (asset, action) = if follow.get() {
                (filled::PAUSE_SVG, "pause")
            } else {
                (filled::PLAY_ARROW_SVG, "follow")
            };
            icon_button()
                .icon(asset)
                .accessibility_label(tr(action))
                .on_click(move || follow.set(!follow.get()));
        });
    gap(10.0);
    rows(app, follow.get());
}

#[tessera]
fn rows(app: App, following: bool) {
    let controller = remember(LazyListController::new);
    let logs = app.with(|s| s.logs);
    let (count, last) = logs.with(|s| (s.lines.len(), s.lines.back().map(|line| line.id.clone())));
    if count == 0 {
        if app.with(|s| s.store).with(|s| s.notice.is_none()) {
            label(tr("no-logs"));
        }
        return;
    }
    if following {
        launch(last, async move {
            controller.with_mut(|list| list.scroll_to_item(count - 1, Dp(0.0)));
        });
    }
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
            move |i| logs.with(|s| s.lines.get(i).map(|line| line.id.clone())),
            move |i| {
                if let Some(message) =
                    logs.with(|s| s.lines.get(i).map(|line| line.message.clone()))
                {
                    text(message).style(TextStyle {
                        font_family: Some("Fira Mono"),
                        ..style(14.0, 500)
                    });
                }
            },
        );
}
