// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use tessera_components::md3::theme::MaterialTheme;
use tessera_components::{
    column::column,
    md3::{button::button, lazy_list::lazy_column, text::text},
    row::row,
};
use tessera_foundation::modifier::ModifierExt as _;
use tessera_ui::{Dp, Modifier, tessera, use_context};

use crate::{
    api::{App, files},
    components::{card, gap, heading, label, style, tr},
};

#[tessera]
pub fn migration(app: App) {
    let store = app.with(|s| s.store);
    let stopped = store.with(|s| {
        s.containers
            .iter()
            .flatten()
            .enumerate()
            .filter_map(|(index, item)| (!item.active).then_some(index))
            .collect::<Vec<_>>()
    });
    let list = lazy_column()
        .modifier(Modifier::new().fill_max_size())
        .item_spacing(Dp(12.0));
    list.item(move || {
        column()
            .modifier(card(
                use_context::<MaterialTheme>().unwrap().get().color_scheme,
            ))
            .children(move || {
                for operation in ["install", "import"] {
                    let enabled = store.with(|s| s.writable("") && s.containers.is_some());
                    button()
                        .enabled(enabled)
                        .modifier(Modifier::new().fill_max_width())
                        .on_click(move || files::run(app, operation, String::new(), None))
                        .child(move || text(tr(operation)));
                    if operation == "install" {
                        gap(12.0);
                    }
                }
            });
    });
    list.item(|| heading("archive-title"));
    if stopped.is_empty() {
        list.item(|| label(tr("no-stopped")));
    }
    let name_at = move |i: usize| store.with(|s| Some(s.containers.as_ref()?.get(i)?.name.clone()));
    list.items_from_iter_with_key(
        stopped,
        move |_, &i| name_at(i),
        move |_, &i| {
            let Some(name) = name_at(i) else { return };
            column()
                .modifier(card(
                    use_context::<MaterialTheme>().unwrap().get().color_scheme,
                ))
                .children(move || {
                    text(name.clone()).style(style(17.0, 600));
                    gap(8.0);
                    let name = name.clone();
                    row().children(move || {
                        for operation in ["backup", "export"] {
                            let target = name.clone();
                            button()
                                .tonal()
                                .enabled(store.with(|s| s.writable(&target)))
                                .on_click(move || files::run(app, operation, target.clone(), None))
                                .child(move || text(tr(operation)));
                            gap(8.0);
                        }
                    });
                });
        },
    );
}
