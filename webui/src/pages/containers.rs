// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use tessera_components::md3::theme::MaterialTheme;
use tessera_components::{
    alignment::CrossAxisAlignment,
    column::column,
    md3::{
        button::button,
        dialog::{basic_dialog, dialog},
        icon::icon,
        icon_button::icon_button,
        lazy_list::lazy_column,
        material_icons::filled,
        tabs::{tab, tabs},
        text::text,
        text_field::text_field,
    },
    row::row,
};
use tessera_foundation::modifier::ModifierExt as _;
use tessera_ui::{Dp, Modifier, State, remember, tessera, use_context};

use crate::{
    api::{self, App, open},
    components::{card, gap, heading, indicator, label, style, tr},
    res::I18N,
    state::{Action, Container, Page, bytes, matches_search, percent},
};
use super::dashboard;

#[tessera]
pub fn list(app: App, mobile: bool, overview: bool) {
    const FILTERS: [(&str, Option<bool>); 3] = [
        ("all", None),
        ("running", Some(true)),
        ("stopped", Some(false)),
    ];
    let query = remember(String::new);
    let filter = remember(|| 0usize);
    let store = app.with(|s| s.store);
    if !overview {
        row()
            .modifier(Modifier::new().fill_max_width())
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .children(move || {
                text_field()
                    .outlined()
                    .modifier(Modifier::new().weight(1.0))
                    .placeholder(tr("search"))
                    .accessibility_label(tr("search"))
                    .leading_icon(|| icon().painter(filled::SEARCH_SVG))
                    .on_change(move |value| {
                        query.set_if_changed(value.to_ascii_lowercase());
                        value
                    });
                gap(8.0);
                button()
                    .enabled(store.with(|s| s.writable("")))
                    .on_click(move || open(app, Page::Config(None)))
                    .child(|| text(tr("create")));
            });
        gap(8.0);
        tabs(filter.get())
            .modifier(Modifier::new().fill_max_width())
            .tab_padding(Dp(8.0))
            .on_select(move |index| filter.set(index))
            .content(|row| {
                for (id, _) in FILTERS {
                    tab(row).label(tr(id));
                }
            });
        gap(10.0);
    }
    let search = query.get();
    let status = FILTERS[filter.get()].1;
    let Some((count, active, rows)) = store.with(|s| {
        let items = s.containers.as_ref()?;
        let mut active = 0;
        let mut rows = Vec::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            active += usize::from(item.active);
            if status.is_none_or(|status| item.active == status)
                && matches_search(&item.name, &search)
            {
                rows.push(i);
            }
        }
        Some((items.len(), active, rows))
    }) else {
        if store.with(|s| s.notice.is_none()) {
            label(tr("loading"));
        }
        return;
    };
    let list = lazy_column()
        .modifier(Modifier::new().fill_max_width().weight(1.0))
        .item_spacing(Dp(12.0));
    if overview {
        let stats = app.with(|s| s.stats);
        list.item(move || dashboard::totals(count, active))
            .item(move || dashboard::charts(stats, mobile))
            .item(|| heading("containers"));
    }
    if rows.is_empty() {
        list.item(move || label(tr(if count == 0 { "empty" } else { "no-match" })));
    }
    list.items_from_iter_with_key(
        rows,
        move |_, &i| store.with(|s| Some(s.containers.as_ref()?.get(i)?.name.clone())),
        move |_, &i| {
            if let Some(item) = store.with(|s| s.containers.as_ref()?.get(i).cloned()) {
                entry(app, item, mobile, overview);
            }
        },
    );
}

#[tessera]
fn resources(app: App, name: String, active: bool) {
    let usage = if active {
        app.with(|s| s.stats).with(|stats| {
            stats
                .get(&name)
                .filter(|m| m.active)
                .map(|m| (m.cpu.usage_percent, m.memory.usage_bytes))
        })
    } else {
        None
    };
    let (cpu, memory) = usage.unwrap_or_default();
    label(format!(
        "CPU {}     {} {}",
        percent(cpu),
        tr("memory"),
        bytes(memory)
    ));
}

#[tessera]
fn entry(app: App, item: Container, mobile: bool, overview: bool) {
    column()
        .modifier(card(
            use_context::<MaterialTheme>().unwrap().get().color_scheme,
        ))
        .children(move || {
            let name = item.name.clone();
            let pid = item.pid;
            let active = item.active;
            row()
                .modifier(Modifier::new().fill_max_width())
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .children(move || {
                    let title = name.clone();
                    column()
                        .modifier(Modifier::new().weight(1.0))
                        .children(move || {
                            text(title.clone())
                                .style(style(17.0, 600))
                                .single_line(true);
                            if !mobile && overview {
                                resources(app, title.clone(), active);
                            } else if !mobile {
                                label(format!("PID {}", crate::components::display(pid)));
                            }
                        });
                    indicator(tr(if active { "running" } else { "stopped" }), active);
                    if !overview {
                        let target = name.clone();
                        icon_button()
                            .icon(filled::SETTINGS_SVG)
                            .accessibility_label(tr("config"))
                            .on_click(move || open(app, Page::Config(Some(target.clone()))));
                    }
                    if !mobile {
                        gap(18.0);
                        actions(app, name.clone(), active, true);
                    }
                });
            if mobile {
                if overview {
                    resources(app, item.name.clone(), active);
                } else {
                    label(format!("PID {}", crate::components::display(pid)));
                }
                gap(6.0);
                row().children({
                    let name = item.name.clone();
                    move || actions(app, name.clone(), active, true)
                });
            }
        });
}

#[tessera]
pub fn actions(app: App, name: String, active: bool, details: bool) {
    let pending = remember(|| None::<Action>);
    let store = app.with(|s| s.store);
    let enabled = store.with(|s| s.writable(&name));
    if details {
        let name = name.clone();
        button()
            .text()
            .on_click(move || open(app, Page::Detail(name.clone())))
            .child(|| text(tr("details")));
    }
    if store.with(|s| s.busy.contains(&name)) {
        label(tr("working"));
    } else if active {
        button()
            .text()
            .enabled(enabled)
            .on_click(move || pending.set(Some(Action::Restart)))
            .child(|| text(tr("restart")));
        button()
            .tonal()
            .enabled(enabled)
            .on_click(move || pending.set(Some(Action::Stop)))
            .child(|| text(tr("stop")));
    } else {
        let name = name.clone();
        button()
            .enabled(enabled)
            .on_click(move || api::operate(app, name.clone(), Action::Start))
            .child(|| text(tr("start")));
    }
    if let Some(action) = pending.get() {
        confirm(app, name, action, pending, enabled && active);
    }
}

#[tessera]
fn confirm(app: App, name: String, action: Action, pending: State<Option<Action>>, enabled: bool) {
    let id = if action == Action::Stop {
        "confirm-stop"
    } else {
        "confirm-restart"
    };
    let title = I18N.format(id, [("name", name.clone().into())]);
    dialog(move || pending.set(None))
        .accessibility_label(title.clone())
        .content(move || {
            let target = name.clone();
            basic_dialog()
                .headline(title.clone())
                .dismiss_button(move || {
                    button()
                        .text()
                        .on_click(move || pending.set(None))
                        .child(|| text(tr("cancel")));
                })
                .confirm_button(move || {
                    let name = target.clone();
                    button()
                        .enabled(enabled)
                        .color(
                            use_context::<MaterialTheme>()
                                .unwrap()
                                .get()
                                .color_scheme
                                .error,
                        )
                        .on_click(move || {
                            pending.set(None);
                            api::operate(app, name.clone(), action);
                        })
                        .child(move || text(tr(action.verb())));
                });
        });
}
