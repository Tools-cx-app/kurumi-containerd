// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use tessera_components::md3::theme::MaterialTheme;
use tessera_components::{
    alignment::CrossAxisAlignment,
    column::column,
    md3::{button::button, lazy_list::lazy_column},
    row::row,
};
use tessera_foundation::modifier::ModifierExt as _;
use tessera_ui::{Dp, Modifier, tessera, use_context};

use crate::{
    api::{App, open, terminal},
    components::{card, display, indicator, label, pair, tr},
    state::{Container, LogSource, Metrics, Page, Usage, bytes},
};
use super::{containers::actions, dashboard::charts};

#[tessera]
pub fn details(app: App, name: String, mobile: bool) {
    let store = app.with(|s| s.store);
    let Some(info) = store.with(|s| s.detail.clone()) else {
        if store.with(|s| s.notice.is_none()) {
            label(tr("loading"));
        }
        return;
    };
    let stats = app.with(|s| s.stats);
    let active = info.active;
    let manager = info.service_manager();
    let list = lazy_column()
        .modifier(Modifier::new().fill_max_size())
        .item_spacing(Dp(12.0));
    let target = name.clone();
    list.item(move || {
        let name = name.clone();
        let logs = LogSource::Container(name.clone());
        row()
            .modifier(Modifier::new().fill_max_width())
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .children(move || {
                actions(app, name.clone(), active, false);
                let logs = logs.clone();
                button()
                    .text()
                    .on_click(move || open(app, Page::Logs(logs.clone())))
                    .child(|| tessera_components::md3::text::text(tr("logs")));
            });
    });
    list.item(move || {
        let name = target.clone();
        row().children(move || {
            let config = name.clone();
            button()
                .text()
                .on_click(move || open(app, Page::Config(Some(config.clone()))))
                .child(|| tessera_components::md3::text::text(tr("config")));
            if active {
                let enabled = store.with(|s| s.writable(&name));
                let services = name.clone();
                button()
                    .text()
                    .enabled(enabled)
                    .on_click(move || open(app, Page::Services(services.clone(), manager)))
                    .child(|| tessera_components::md3::text::text(tr("services")));
                let target = name.clone();
                button()
                    .tonal()
                    .enabled(enabled)
                    .on_click(move || terminal::open(app, target.clone()))
                    .child(|| tessera_components::md3::text::text(tr("terminal")));
            }
        });
    });
    list.item(move || charts(stats, mobile));
    list.item(move || {
        let metrics = stats.with(|s| s.get(&info.name).cloned());
        let panel = properties(info.clone());
        if let Some(metrics) = metrics {
            panel.metrics(metrics);
        }
    });
}

fn usage(value: &Usage) -> String {
    format!(
        "{} / {}",
        bytes(value.usage_bytes),
        bytes(value.limit_bytes)
    )
}

#[tessera]
fn properties(info: Container, metrics: Option<Metrics>) {
    column()
        .modifier(card(
            use_context::<MaterialTheme>().unwrap().get().color_scheme,
        ))
        .children(move || {
            indicator(
                tr(if info.active { "running" } else { "stopped" }),
                info.active,
            );
            pair("UUID".into(), display(info.uuid.as_ref()));
            pair("PID".into(), display(info.pid));
            pair(tr("isolation"), display(info.isolation.as_ref()));
            pair(tr("init"), display(info.init_system.as_ref()));
            pair(tr("generation"), display(info.generation));
            let seconds = metrics
                .as_ref()
                .and_then(|m| m.uptime_seconds)
                .or(info.uptime_seconds);
            pair(
                tr("uptime"),
                display(
                    seconds.map(|s| format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)),
                ),
            );
            if let Some(m) = &metrics {
                pair(tr("memory"), usage(&m.memory));
                pair(tr("swap"), usage(&m.swap));
                pair(
                    tr("pids"),
                    format!(
                        "{} / {}",
                        display(m.pids.current.or(info.processes)),
                        display(m.pids.limit)
                    ),
                );
                pair(tr("read"), bytes(m.io.read_bytes));
                pair(tr("write"), bytes(m.io.write_bytes));
            } else {
                pair(tr("pids"), display(info.processes));
            }
        });
}
