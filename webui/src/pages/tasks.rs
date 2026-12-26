// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use tessera_components::md3::theme::MaterialTheme;
use tessera_components::{
    alignment::CrossAxisAlignment,
    column::column,
    md3::{button::button, lazy_list::lazy_column, text::text},
    row::row,
};
use tessera_foundation::modifier::ModifierExt as _;
use tessera_ui::{Dp, Modifier, tessera, use_context};

use crate::{
    api::{App, files, open},
    components::{card, gap, label, pair, style, tr},
    state::{Page, Task},
};

fn phase(task: &Task) -> String {
    let mut status = tr(if task.phase == "failed" {
        "failed-task"
    } else {
        &task.phase
    });
    if let Some(progress) = task.progress {
        status.push_str(&format!(" · {progress}%"));
    }
    status
}

#[tessera]
pub fn list(app: App) {
    let store = app.with(|s| s.store);
    let Some(tasks) = store.with(|s| s.tasks.clone()) else {
        if store.with(|s| s.notice.is_none()) {
            label(tr("loading"));
        }
        return;
    };
    if tasks.is_empty() {
        label(tr("no-tasks"));
    }
    let list = lazy_column()
        .modifier(Modifier::new().fill_max_size())
        .item_spacing(Dp(12.0));
    let keys = tasks.clone();
    list.items_with_key(
        tasks.len(),
        move |i| keys[i].id.clone(),
        move |i| {
            let tasks = tasks.clone();
            row()
                .modifier(card(
                    use_context::<MaterialTheme>().unwrap().get().color_scheme,
                ))
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .children(move || {
                    let id = tasks[i].id.clone();
                    let tasks = tasks.clone();
                    column()
                        .modifier(Modifier::new().weight(1.0))
                        .children(move || {
                            let info = &tasks[i];
                            text(info.container.clone())
                                .style(style(17.0, 600))
                                .single_line(true);
                            label(format!("{} · {}", tr(&info.operation), phase(info)));
                        });
                    button()
                        .text()
                        .on_click(move || open(app, Page::Task(id.clone())))
                        .child(|| text(tr("details")));
                });
        },
    );
}

#[tessera]
pub fn details(app: App) {
    let store = app.with(|s| s.store);
    let Some(task) = app.with(|s| s.task).get() else {
        if store.with(|s| s.notice.is_none()) {
            label(tr("loading"));
        }
        return;
    };
    lazy_column()
        .modifier(Modifier::new().fill_max_size())
        .item(move || {
            let task = task.clone();
            column()
                .modifier(card(
                    use_context::<MaterialTheme>().unwrap().get().color_scheme,
                ))
                .children(move || {
                    pair(tr("container"), task.container.clone());
                    pair(tr("operation"), tr(&task.operation));
                    pair(tr("phase"), phase(&task));
                    pair("ID".into(), task.id.clone());
                    if let Some(error) = &task.error {
                        pair(tr("error"), error.clone());
                    }
                    if let Some(id) = &task.file_id {
                        if store.with(|s| s.removed.contains(id)) {
                            label(tr("deleted"));
                        } else {
                            for action in ["download", "delete"] {
                                let enabled = store.with(|s| {
                                    !s.transferring && (action == "download" || !s.read_only)
                                });
                                let name = task.container.clone();
                                let id = id.clone();
                                gap(10.0);
                                button()
                                    .tonal()
                                    .enabled(enabled)
                                    .modifier(Modifier::new().fill_max_width())
                                    .on_click(move || {
                                        files::run(app, action, name.clone(), Some(id.clone()))
                                    })
                                    .child(move || text(tr(action)));
                            }
                        }
                    }
                });
        });
}
