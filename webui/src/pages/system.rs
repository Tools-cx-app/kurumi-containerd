use tessera_components::md3::theme::MaterialTheme;
use tessera_components::{column::column, md3::lazy_list::lazy_column};
use tessera_foundation::modifier::ModifierExt as _;
use tessera_ui::{Dp, Modifier, tessera, use_context};

use crate::{
    api::App,
    components::{card, heading, indicator, label, pair, tr},
};

fn availability(available: bool) -> String {
    tr(if available {
        "available"
    } else {
        "unavailable"
    })
}

#[tessera]
pub fn system(app: App) {
    let (version, available, report) = app
        .with(|s| s.store)
        .with(|s| (s.version.clone(), s.available, s.report.clone()));
    let list = lazy_column()
        .modifier(Modifier::new().fill_max_size())
        .item_spacing(Dp(12.0));
    list.item(move || {
        let version = version.clone();
        column()
            .modifier(card(
                use_context::<MaterialTheme>().unwrap().get().color_scheme,
            ))
            .children(move || {
                pair(tr("version"), version.clone());
                pair(tr("daemon"), availability(available));
            });
    });
    if let Some(report) = report {
        list.item(|| heading("capabilities"));
        list.item(move || {
            let host = report.host.clone();
            let available = report.required_namespaces_available;
            column()
                .modifier(card(
                    use_context::<MaterialTheme>().unwrap().get().color_scheme,
                ))
                .children(move || {
                    pair(tr("host"), host.clone());
                    pair(tr("namespaces"), availability(available));
                });
        });
        for item in report.capabilities {
            list.item_with_key(item.name.clone(), move || {
                let item = item.clone();
                column()
                    .modifier(card(
                        use_context::<MaterialTheme>().unwrap().get().color_scheme,
                    ))
                    .children(move || {
                        indicator(
                            format!("{} · {}", item.name, availability(item.available)),
                            item.available,
                        );
                        label(item.detail.clone());
                    });
            });
        }
    }
}
