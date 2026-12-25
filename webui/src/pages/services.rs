use tessera_components::{
    alignment::CrossAxisAlignment,
    column::column,
    md3::{
        button::button, lazy_list::lazy_column, text::text, text_field::text_field,
        theme::MaterialTheme,
    },
    row::row,
};
use tessera_foundation::modifier::ModifierExt as _;
use tessera_ui::{Dp, Modifier, remember, tessera, use_context};

use crate::{
    api::{App, services::run},
    components::{card, gap, indicator, label, pair, style, tr},
    state::matches_search,
};

#[tessera]
pub fn services(app: App, name: String) {
    let store = app.with(|s| s.store);
    let query = remember(String::new);
    let Some((units, selected, message, busy)) = store.with(|s| {
        s.services.as_ref().map(|state| {
            (
                state.units.clone(),
                state.selected.clone(),
                state.message.clone(),
                state.busy,
            )
        })
    }) else {
        if store.with(|s| s.notice.is_none()) {
            label(tr("loading"));
        }
        return;
    };
    let enabled = !busy && store.with(|s| s.writable(&name));
    let target = name.clone();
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
            let name = target.clone();
            button()
                .text()
                .enabled(enabled && !query.get().is_empty())
                .on_click(move || run(app, name.clone(), query.get(), "status"))
                .child(|| text(tr("status")));
        });
    gap(10.0);
    if busy {
        label(tr("working"));
    }
    if let Some(unit) = selected {
        panel(app, name.clone(), unit, enabled);
        gap(10.0);
    }
    let list = lazy_column()
        .modifier(Modifier::new().fill_max_width().weight(1.0))
        .item_spacing(Dp(10.0));
    if !message.is_empty() {
        list.item(move || label(message.clone()));
    }
    if units.is_empty() {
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
            let name = name.clone();
            let units = units.clone();
            column()
                .modifier(card(
                    use_context::<MaterialTheme>().unwrap().get().color_scheme,
                ))
                .children(move || {
                    let units = units.clone();
                    let name = name.clone();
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
                            let name = name.clone();
                            button()
                                .text()
                                .modifier(Modifier::new().weight(1.0))
                                .enabled(enabled)
                                .on_click(move || run(app, name.clone(), target.clone(), "status"))
                                .child(move || text(title.clone()).single_line(true));
                            indicator(
                                format!("{} · {}", unit.runtime_state, unit.enabled_state),
                                unit.runtime_state == "active",
                            );
                        });
                });
        },
    );
}

#[tessera]
fn panel(app: App, name: String, unit: String, enabled: bool) {
    let store = app.with(|s| s.store);
    let summary = store.with(|s| s.services.as_ref()?.summary.clone());
    column()
        .modifier(card(
            use_context::<MaterialTheme>().unwrap().get().color_scheme,
        ))
        .children(move || {
            text(unit.clone()).style(style(17.0, 600)).single_line(true);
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
                let target = name.clone();
                let unit = unit.clone();
                row().children(move || {
                    for &action in actions {
                        let name = target.clone();
                        let unit = unit.clone();
                        button()
                            .text()
                            .enabled(enabled)
                            .on_click(move || run(app, name.clone(), unit.clone(), action))
                            .child(move || text(tr(action)));
                    }
                });
            }
        });
}
