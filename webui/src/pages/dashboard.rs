use std::collections::VecDeque;
use std::fmt::Write as _;

use tessera_components::md3::theme::MaterialTheme;
use tessera_components::{column::column, image::image, md3::text::text, row::row};
use tessera_foundation::modifier::ModifierExt as _;
use tessera_ui::{Dp, Modifier, State, tessera, use_context};

use crate::{
    components::{card, gap, label, style, tr},
    state::{Store, bytes, percent},
};

#[tessera]
pub fn totals(total: usize, active: usize) {
    row()
        .modifier(card(
            use_context::<MaterialTheme>().unwrap().get().color_scheme,
        ))
        .children(move || {
            for (id, value) in [
                ("all", total),
                ("running", active),
                ("stopped", total - active),
            ] {
                column()
                    .modifier(Modifier::new().weight(1.0))
                    .children(move || {
                        label(tr(id));
                        text(value.to_string()).style(style(28.0, 600));
                    });
            }
        });
}

#[tessera]
pub fn charts(store: State<Store>, mobile: bool) {
    if mobile {
        column()
            .modifier(Modifier::new().fill_max_width())
            .children(move || {
                chart(store, true, mobile);
                gap(12.0);
                chart(store, false, mobile);
            });
    } else {
        row()
            .modifier(Modifier::new().fill_max_width())
            .children(move || {
                chart(store, true, mobile);
                gap(16.0);
                chart(store, false, mobile);
            });
    }
}

#[tessera]
fn chart(store: State<Store>, cpu: bool, mobile: bool) {
    let history = store.with(|s| {
        if cpu {
            s.cpu_history.clone()
        } else {
            s.memory_history.clone()
        }
    });
    let last = history.back().copied().flatten();
    let value = if cpu {
        percent(last)
    } else {
        bytes(last.map(|n| n as u64))
    };
    let modifier = if mobile {
        card(use_context::<MaterialTheme>().unwrap().get().color_scheme)
    } else {
        Modifier::new().weight(1.0).then(card(
            use_context::<MaterialTheme>().unwrap().get().color_scheme,
        ))
    };
    column().modifier(modifier).children(move || {
        label(tr(if cpu { "cpu" } else { "memory" }));
        text(value.clone()).style(style(23.0, 600));
        gap(8.0);
        let dark = use_context::<MaterialTheme>()
            .unwrap()
            .get()
            .color_scheme
            .is_dark;
        let ink = match (cpu, dark) {
            (true, false) => "#048164",
            (true, true) => "#6ae2b1",
            (false, false) => "#4569bd",
            (false, true) => "#a1bbff",
        };
        image()
            .modifier(
                Modifier::new()
                    .fill_max_width()
                    .height(Dp(if mobile { 56.0 } else { 92.0 })),
            )
            .painter(plot(&history, ink));
    });
}

// Leave gaps at unavailable samples. Scale to the observed maximum, including multi-core CPU.
fn plot(history: &VecDeque<Option<f64>>, ink: &str) -> Vec<u8> {
    let peak = history.iter().flatten().copied().fold(1.0, f64::max);
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="80"><path d="M0 4H400 M0 40H400 M0 76H400" fill="none" stroke="{ink}" stroke-opacity="0.2"/>"#
    );
    let mut previous = None;
    for (index, value) in history.iter().enumerate() {
        let Some(value) = value else {
            previous = None;
            continue;
        };
        let x = 4 + (40 - history.len() + index) * 10;
        let y = 76.0 - value / peak * 70.0;
        if let Some((px, py)) = previous {
            write!(svg, r#"<path d="M{px} {py}L{x} {y}V76H{px}Z" fill="{ink}" opacity="0.12"/><path d="M{px} {py}L{x} {y}" stroke="{ink}" stroke-width="2.5" stroke-linecap="round"/>"#).unwrap();
        } else {
            write!(svg, r#"<circle cx="{x}" cy="{y}" r="2" fill="{ink}"/>"#).unwrap();
        }
        previous = Some((x, y));
    }
    svg.push_str("</svg>");
    svg.into_bytes()
}
