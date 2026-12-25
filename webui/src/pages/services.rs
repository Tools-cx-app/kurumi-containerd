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
                    query.set(value.trim().to_owned());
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
    let filter = query.get().to_ascii_lowercase();
    for unit in units
        .into_iter()
        .filter(|unit| unit.unit.to_ascii_lowercase().contains(&filter))
    {
        let name = name.clone();
        list.item_with_key(unit.unit.clone(), move || {
            let name = name.clone();
            let unit = unit.clone();
            column()
                .modifier(card(
                    use_context::<MaterialTheme>().unwrap().get().color_scheme,
                ))
                .children(move || {
                    let unit = unit.clone();
                    let name = name.clone();
                    if let Some(description) = &unit.description {
                        label(description.clone());
                    }
                    row()
                        .modifier(Modifier::new().fill_max_width())
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .children(move || {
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
        });
    }
}

#[tessera]
fn panel(app: App, name: String, unit: String, enabled: bool) {
    let store = app.with(|s| s.store);
    let summary = store.with(|s| {
        s.services
            .as_ref()?
            .status
            .as_ref()
            .map(|status| status["summary"].clone())
    });
    column()
        .modifier(card(
            use_context::<MaterialTheme>().unwrap().get().color_scheme,
        ))
        .children(move || {
            text(unit.clone()).style(style(17.0, 600)).single_line(true);
            if let Some(summary) = &summary {
                let state = summary["runtime_state"].as_str().unwrap_or("—");
                let health = summary["aggregate_health"].as_str().unwrap_or("—");
                let startup = summary["enabled_state"].as_str().unwrap_or("—");
                label(format!("{state} · {health} · {startup}"));
                if let Some(pid) = summary["main_pid"].as_u64() {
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
