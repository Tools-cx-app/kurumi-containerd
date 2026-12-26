// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use tessera_components::{
    alignment::CrossAxisAlignment,
    column::column,
    md3::{
        button::button,
        lazy_list::{LazyListController, lazy_column},
        tabs::{tab, tabs},
        text::text,
        text_field::text_field,
        theme::MaterialTheme,
    },
    row::row,
};
use tessera_foundation::modifier::ModifierExt as _;
use tessera_ui::{Dp, Modifier, launch, remember, tessera, use_context};

use crate::{
    api::{App, open, services::run},
    components::{card, gap, indicator, label, pair, style, tr},
    state::{Page, ServiceManager, matches_search},
};

const MANAGERS: [(ServiceManager, &str); 3] = [
    (ServiceManager::Servicectl, "servicectl"),
    (ServiceManager::OpenRc, "OpenRC"),
    (ServiceManager::Systemd, "systemd"),
];

#[tessera]
pub fn services(app: App, name: String, manager: ServiceManager) {
    let store = app.with(|s| s.store);
    let busy = store.with(|s| s.services.as_ref().is_some_and(|state| state.busy));
    let selected = MANAGERS.iter().position(|(m, _)| *m == manager).unwrap();
    let target = name.clone();
    tabs(selected)
        .modifier(Modifier::new().fill_max_width())
        .enabled(!busy)
        .scrollable(true)
        .edge_padding(Dp(0.0))
        .tab_padding(Dp(10.0))
        .on_select(move |index| {
            if index != selected {
                open(app, Page::Services(target.clone(), MANAGERS[index].0));
            }
        })
        .content(|row| {
            for (_, name) in MANAGERS {
                tab(row).label(name);
            }
        });
    gap(12.0);
    let Some((units, selected, message)) = store.with(|s| {
        let state = s.services.as_ref()?;
        Some((
            state.units.clone(),
            state.selected.clone(),
            state.message.clone(),
        ))
    }) else {
        if store.with(|s| s.notice.is_none()) {
            label(tr("loading"));
        }
        return;
    };
    let enabled = !busy && store.with(|s| s.writable(&name));
    let query = remember(String::new);
    row()
        .modifier(Modifier::new().fill_max_width())
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .children(move || {
            text_field()
                .outlined()
                .label(tr("unit"))
                .accessibility_label(tr("unit"))
                .modifier(Modifier::new().weight(1.0))
                .on_change(move |value| {
                    query.set_if_changed(value.trim().to_owned());
                    value
                });
            button()
                .text()
                .enabled(enabled && !query.get().is_empty())
                .on_click(move || run(app, query.get(), "status"))
                .child(|| text(tr("status")));
        });
    gap(10.0);
    if busy {
        label(tr("working"));
    }
    let controller = remember(LazyListController::new);
    launch(busy, async move {
        if busy {
            controller.with_mut(|list| list.scroll_to_item(0, Dp(0.0)));
        }
    });
    let list = lazy_column()
        .controller(controller)
        .modifier(Modifier::new().fill_max_width().weight(1.0))
        .item_spacing(Dp(10.0));
    if let Some(unit) = selected {
        list.item(move || panel(app, manager, unit.clone(), enabled));
    }
    if !message.is_empty() {
        list.item(move || label(message.clone()));
    } else if units.is_empty() {
        list.item(|| label(tr("no-services")));
    }
    let filter = query.get();
    let rows = units
        .iter()
        .enumerate()
        .filter_map(|(i, unit)| matches_search(&unit.unit, &filter).then_some(i))
        .collect::<Vec<_>>();
    let keys = units.clone();
    list.items_from_iter_with_key(
        rows,
        move |_, &i| keys[i].unit.clone(),
        move |_, &i| {
            let units = units.clone();
            column()
                .modifier(card(
                    use_context::<MaterialTheme>().unwrap().get().color_scheme,
                ))
                .children(move || {
                    let units = units.clone();
                    if let Some(description) = &units[i].description {
                        label(description.clone());
                    }
                    row()
                        .modifier(Modifier::new().fill_max_width())
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .children(move || {
                            let unit = &units[i];
                            let title = unit.unit.clone();
                            let target = title.clone();
                            button()
                                .text()
                                .modifier(Modifier::new().weight(1.0))
                                .enabled(enabled)
                                .on_click(move || run(app, target.clone(), "status"))
                                .child(move || text(title.clone()).single_line(true));
                            indicator(
                                format!("{} · {}", unit.runtime_state, unit.enabled_state),
                                matches!(unit.runtime_state.as_str(), "active" | "started"),
                            );
                        });
                });
        },
    );
}

#[tessera]
fn panel(app: App, manager: ServiceManager, unit: String, enabled: bool) {
    let store = app.with(|s| s.store);
    let summary = store.with(|s| s.services.as_ref()?.summary.clone());
    column()
        .modifier(card(
            use_context::<MaterialTheme>().unwrap().get().color_scheme,
        ))
        .children(move || {
            text(unit.clone()).style(style(17.0, 600)).single_line(true);
            if manager == ServiceManager::OpenRc {
                label(tr("openrc-runlevel"));
            }
            if let Some(summary) = &summary {
                let state = summary.runtime_state.as_deref().unwrap_or("—");
                let health = summary.aggregate_health.as_deref().unwrap_or("—");
                let startup = summary.enabled_state.as_deref().unwrap_or("—");
                label(format!("{state} · {health} · {startup}"));
                if let Some(pid) = summary.main_pid {
                    pair("PID".to_owned(), pid.to_string());
                }
            }
            for actions in [
                &["start", "stop", "restart"][..],
                &["enable", "disable"][..],
            ] {
                let unit = unit.clone();
                row().children(move || {
                    for &action in actions {
                        let unit = unit.clone();
                        button()
                            .text()
                            .enabled(enabled)
                            .on_click(move || run(app, unit.clone(), action))
                            .child(move || text(tr(action)));
                    }
                });
            }
        });
}
