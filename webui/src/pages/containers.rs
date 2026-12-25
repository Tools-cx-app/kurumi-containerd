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
    state::{Action, Container, Page, bytes, percent},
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
                        query.set(value.to_ascii_lowercase());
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
    let Some(items) = store.with(|s| s.containers.clone()) else {
        if store.with(|s| s.notice.is_none()) {
            label(tr("loading"));
        }
        return;
    };
    let count = items.len();
    let active = items.iter().filter(|item| item.active).count();
    let search = query.get();
    let status = FILTERS[filter.get()].1;
    let list = lazy_column()
        .modifier(Modifier::new().fill_max_width().weight(1.0))
        .item_spacing(Dp(12.0));
    if overview {
        list.item(move || dashboard::totals(count, active))
            .item(move || dashboard::charts(store, mobile))
            .item(|| heading("containers"));
    }
    let mut empty = true;
    for item in items {
        if status.is_some_and(|status| item.active != status)
            || !item.name.to_ascii_lowercase().contains(&search)
        {
            continue;
        }
        empty = false;
        list.item_with_key(item.name.clone(), move || {
            entry(app, item.clone(), mobile, overview)
        });
    }
    if empty {
        list.item(move || label(tr(if count == 0 { "empty" } else { "no-match" })));
    }
}

#[tessera]
fn entry(app: App, item: Container, mobile: bool, overview: bool) {
    let store = app.with(|s| s.store);
    let metrics = store.with(|s| {
        s.stats
            .iter()
            .find(|m| m.name == item.name && m.active && item.active)
            .cloned()
    });
    let resources = if overview {
        let cpu = percent(metrics.as_ref().and_then(|m| m.cpu.usage_percent));
        let memory = bytes(metrics.and_then(|m| m.memory.usage_bytes));
        format!("CPU {cpu}     {} {memory}", tr("memory"))
    } else {
        format!("PID {}", crate::components::display(item.pid))
    };
    column()
        .modifier(card(
            use_context::<MaterialTheme>().unwrap().get().color_scheme,
        ))
        .children(move || {
            let name = item.name.clone();
            let summary = resources.clone();
            let active = item.active;
            row()
                .modifier(Modifier::new().fill_max_width())
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .children(move || {
                    let title = name.clone();
                    let summary = summary.clone();
                    column()
                        .modifier(Modifier::new().weight(1.0))
                        .children(move || {
                            text(title.clone())
                                .style(style(17.0, 600))
                                .single_line(true);
                            if !mobile {
                                label(summary.clone());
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
                label(resources.clone());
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
