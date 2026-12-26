// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fmt::Write as _;

use tessera_components::md3::theme::MaterialTheme;
use tessera_components::{column::column, image::image, md3::text::text, painter::Painter, row::row};
use tessera_foundation::modifier::ModifierExt as _;
use tessera_ui::{Dp, Modifier, State, remember_with_key, tessera, use_context};

use crate::{
    components::{card, gap, label, style, tr},
    state::{History, Statistics, bytes, percent},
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
pub fn charts(stats: State<Statistics>, mobile: bool) {
    if mobile {
        column()
            .modifier(Modifier::new().fill_max_width())
            .children(move || {
                chart(stats, true, mobile);
                gap(12.0);
                chart(stats, false, mobile);
            });
    } else {
        row()
            .modifier(Modifier::new().fill_max_width())
            .children(move || {
                chart(stats, true, mobile);
                gap(16.0);
                chart(stats, false, mobile);
            });
    }
}

#[tessera]
fn chart(stats: State<Statistics>, cpu: bool, mobile: bool) {
    let history = stats.with(|s| if cpu { s.cpu_history } else { s.memory_history });
    let last = history.last().copied().flatten();
    let value = if cpu {
        percent(last)
    } else {
        bytes(last.map(|n| n as u64))
    };
    let colors = use_context::<MaterialTheme>().unwrap().get().color_scheme;
    let ink = match (cpu, colors.is_dark) {
        (true, false) => "#048164",
        (true, true) => "#6ae2b1",
        (false, false) => "#4569bd",
        (false, true) => "#a1bbff",
    };
    let points = history.map(|value| value.map(f64::to_bits));
    let graph = remember_with_key((points, ink), || Painter::from(plot(&history, ink)));
    let modifier = if mobile {
        card(colors)
    } else {
        Modifier::new().weight(1.0).then(card(colors))
    };
    column().modifier(modifier).children(move || {
        label(tr(if cpu { "cpu" } else { "memory" }));
        text(value.clone()).style(style(23.0, 600));
        gap(8.0);
        image()
            .modifier(
                Modifier::new()
                    .fill_max_width()
                    .height(Dp(if mobile { 56.0 } else { 92.0 })),
            )
            .painter(graph.get());
    });
}

// Use one fill and stroke per continuous run, leaving unavailable samples blank.
fn plot(history: &History, ink: &str) -> Vec<u8> {
    let peak = history.iter().flatten().copied().fold(1.0, f64::max);
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="80"><path d="M0 4H400 M0 40H400 M0 76H400" fill="none" stroke="{ink}" stroke-opacity="0.2"/>"#
    );
    let mut path = String::with_capacity(512);
    let mut start = 0;
    for (index, value) in history.iter().enumerate() {
        let Some(value) = value else { continue };
        let x = 4 + index * 10;
        let y = 76.0 - value / peak * 70.0;
        if path.is_empty() {
            start = x;
            write!(path, "M{x} {y:.2}").unwrap();
            write!(svg, r#"<circle cx="{x}" cy="{y:.2}" r="2" fill="{ink}"/>"#).unwrap();
        } else {
            write!(path, "L{x} {y:.2}").unwrap();
        }
        if history.get(index + 1).is_none_or(Option::is_none) {
            if x != start {
                write!(svg, r#"<path d="{path}V76H{start}Z" fill="{ink}" opacity="0.12"/><path d="{path}" fill="none" stroke="{ink}" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>"#).unwrap();
            }
            path.clear();
        }
    }
    svg.push_str("</svg>");
    svg.into_bytes()
}
