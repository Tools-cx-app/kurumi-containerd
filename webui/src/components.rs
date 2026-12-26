// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use tessera_components::{
    alignment::CrossAxisAlignment,
    column::column,
    md3::{
        text::text,
        theme::{MaterialColorScheme, MaterialTheme, TextStyle},
    },
    modifier::ModifierExt as _,
    row::row,
    spacer::spacer,
};
use tessera_foundation::{modifier::ModifierExt as _, shape_def::Shape};
use tessera_ui::{Color, Dp, Modifier, tessera, use_context};

use crate::res::I18N;

pub fn tr(id: &str) -> String {
    I18N.text(id)
}

pub fn style(size: f64, weight: u16) -> TextStyle {
    TextStyle {
        font_size: Dp(size),
        line_height: Some(Dp(size * 1.4)),
        font_weight: weight,
        ..Default::default()
    }
}

pub fn card(colors: MaterialColorScheme) -> Modifier {
    Modifier::new()
        .fill_max_width()
        .background_with_shape(
            colors.surface_container_lowest,
            Shape::rounded_rectangle(Dp(18.0)),
        )
        .padding_all(Dp(16.0))
}

#[tessera]
pub fn gap(size: f64) {
    spacer().modifier(Modifier::new().size(Dp(size), Dp(size)));
}

#[tessera]
pub fn heading(#[prop(into)] id: String) {
    text(tr(&id)).style(style(18.0, 600));
}

#[tessera]
pub fn label(value: String) {
    text(value).style(style(13.0, 500)).color(
        use_context::<MaterialTheme>()
            .unwrap()
            .get()
            .color_scheme
            .on_surface_variant,
    );
}

#[tessera]
pub fn indicator(value: String, positive: bool) {
    let colors = use_context::<MaterialTheme>().unwrap().get().color_scheme;
    let color = if positive {
        if colors.is_dark {
            Color::from_rgb_u8(116, 224, 182)
        } else {
            Color::from_rgb_u8(0, 108, 79)
        }
    } else {
        colors.on_surface_variant
    };
    row()
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .children(move || {
            spacer().modifier(
                Modifier::new()
                    .size(Dp(8.0), Dp(8.0))
                    .background_with_shape(color, Shape::Ellipse),
            );
            gap(7.0);
            text(value.clone()).style(style(13.0, 500)).color(color);
        });
}

#[tessera]
pub fn pair(name: String, value: String) {
    row()
        .modifier(
            Modifier::new()
                .fill_max_width()
                .padding_symmetric(Dp(0.0), Dp(7.0)),
        )
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .children(move || {
            column().modifier(Modifier::new().weight(1.0)).children({
                let name = name.clone();
                move || label(name.clone())
            });
            text(value.clone())
                .modifier(Modifier::new().weight(1.65))
                .style(style(15.0, 500));
        });
}

pub fn display(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "—".into(), |v| v.to_string())
}
