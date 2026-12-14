// Imports
use super::ToolsState;
use crate::document::Background;
use crate::document::background::PatternStyle;
use crate::engine::{EngineView, EngineViewMut};
use crate::store::StrokeKey;
use crate::{DrawableOnDoc, WidgetFlags};
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use piet::RenderContext;
use rnote_compose::eventresult::EventPropagation;
use rnote_compose::ext::{AabbExt, Vector2Ext};
use rnote_compose::penevent::PenProgress;
use rnote_compose::{EventResult, PenEvent, color};
use std::time::Instant;

fn snap_y_to_background_lines(y: f64, background: &Background) -> Option<f64> {
    match background.pattern {
        PatternStyle::Grid | PatternStyle::Lines => {
            let spacing = background.pattern_size[1];
            if spacing > 0.0 && spacing.is_finite() {
                let snapped = (y / spacing).round() * spacing;
                Some(if snapped == 0.0 { 0.0 } else { snapped })
            } else {
                None
            }
        }
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub(super) struct VerticalSpaceTool {
    state: ToolsState,
    start_pos_y: f64,
    pos_y: f64,
    limit_x: Option<(f64, f64)>,
    strokes_below: Vec<StrokeKey>,
}

impl Default for VerticalSpaceTool {
    fn default() -> Self {
        Self {
            state: ToolsState::default(),
            start_pos_y: 0.0,
            pos_y: 0.0,
            limit_x: None,
            strokes_below: vec![],
        }
    }
}

impl VerticalSpaceTool {
    const Y_OFFSET_THRESHOLD: f64 = 0.1;
    const SNAP_START_POS_DIST: f64 = 10.;
    const OFFSET_LINE_COLOR: piet::Color = color::GNOME_BLUES[3];
    const THRESHOLD_LINE_WIDTH: f64 = 3.0;
    const THRESHOLD_LINE_DASH_PATTERN: [f64; 2] = [9.0, 6.0];
    const OFFSET_LINE_WIDTH: f64 = 1.5;
    const FILL_COLOR: piet::Color = color::GNOME_BRIGHTS[2].with_a8(23);
    const THRESHOLD_LINE_COLOR: piet::Color = color::GNOME_GREENS[4].with_a8(240);

    pub(super) fn handle_event(
        &mut self,
        event: PenEvent,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();

        let result = match (&mut self.state, event) {
            (ToolsState::Idle, PenEvent::Down { element, .. }) => {
                let start_pos_y = snap_y_to_background_lines(
                    element.pos[1],
                    &engine_view.document.config.background,
                )
                .unwrap_or(element.pos[1]);
                self.start_pos_y = start_pos_y;
                self.pos_y = start_pos_y;
                let pos_x = element.pos[0];
                let limit_movement_horizontal_borders = engine_view
                    .config
                    .pens_config
                    .tools_config
                    .verticalspace_tool_config
                    .limit_movement_horizontal_borders;
                let limit_movement_vertical_borders = engine_view
                    .config
                    .pens_config
                    .tools_config
                    .verticalspace_tool_config
                    .limit_movement_vertical_borders;
                let y_max = ((self.pos_y / engine_view.document.config.format.height()).floor()
                    + 1.0f64)
                    * engine_view.document.config.format.height();
                let limit_x = {
                    let page_number_hor =
                        (pos_x / engine_view.document.config.format.width()).floor();
                    (
                        page_number_hor * engine_view.document.config.format.width(),
                        (page_number_hor + 1.0f64) * engine_view.document.config.format.width(),
                    )
                };
                self.limit_x = if limit_movement_vertical_borders {
                    Some(limit_x)
                } else {
                    None
                };
                self.strokes_below = engine_view.store.keys_between(
                    self.pos_y,
                    y_max,
                    limit_x,
                    limit_movement_vertical_borders,
                    limit_movement_horizontal_borders,
                );
                widget_flags |= engine_view
                    .document
                    .resize_autoexpand(engine_view.store, engine_view.camera);
                self.state = ToolsState::Active;

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::InProgress,
                }
            }
            (ToolsState::Idle, _) => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            (ToolsState::Active, PenEvent::Down { element, .. }) => {
                let y_offset = if let Some(snapped_y) = snap_y_to_background_lines(
                    element.pos[1],
                    &engine_view.document.config.background,
                ) {
                    snapped_y - self.pos_y
                } else if (element.pos[1] - self.start_pos_y).abs()
                    < VerticalSpaceTool::SNAP_START_POS_DIST
                {
                    self.start_pos_y - self.pos_y
                } else {
                    engine_view.document.snap_position(
                        element.pos - Vector2::new(0., self.pos_y),
                        engine_view.config,
                    )[1]
                };

                if y_offset.abs() > VerticalSpaceTool::Y_OFFSET_THRESHOLD {
                    engine_view
                        .store
                        .translate_strokes(&self.strokes_below, Vector2::new(0.0, y_offset));
                    engine_view
                        .store
                        .translate_strokes_images(&self.strokes_below, Vector2::new(0.0, y_offset));
                    self.pos_y += y_offset;

                    widget_flags.store_modified = true;
                }

                // possibly nudge camera
                widget_flags |= engine_view
                    .camera
                    .nudge_w_pos(element.pos, engine_view.document);
                widget_flags |= engine_view
                    .document
                    .expand_autoexpand(engine_view.camera, engine_view.store);
                engine_view.store.regenerate_rendering_in_viewport_threaded(
                    engine_view.tasks_tx.clone(),
                    false,
                    engine_view.camera.viewport(),
                    engine_view.camera.image_scale(),
                );

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::InProgress,
                }
            }
            (ToolsState::Active, PenEvent::Up { .. }) => {
                engine_view
                    .store
                    .update_geometry_for_strokes(&self.strokes_below);

                widget_flags |= engine_view.store.record(Instant::now());
                widget_flags.store_modified = true;

                widget_flags |= engine_view
                    .document
                    .resize_autoexpand(engine_view.store, engine_view.camera);
                engine_view.store.regenerate_rendering_in_viewport_threaded(
                    engine_view.tasks_tx.clone(),
                    false,
                    engine_view.camera.viewport(),
                    engine_view.camera.image_scale(),
                );

                self.reset();

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
            (ToolsState::Active, PenEvent::Proximity { .. }) => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::InProgress,
            },
            (ToolsState::Active, PenEvent::KeyPressed { .. }) => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::InProgress,
            },
            (ToolsState::Active, PenEvent::Text { .. }) => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::InProgress,
            },
            (ToolsState::Active, PenEvent::Cancel) => {
                widget_flags |= engine_view
                    .document
                    .resize_autoexpand(engine_view.store, engine_view.camera);
                engine_view.store.regenerate_rendering_in_viewport_threaded(
                    engine_view.tasks_tx.clone(),
                    false,
                    engine_view.camera.viewport(),
                    engine_view.camera.image_scale(),
                );

                self.reset();

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
        };

        (result, widget_flags)
    }

    fn reset(&mut self) {
        self.start_pos_y = 0.0;
        self.pos_y = 0.0;
        self.state = ToolsState::Idle;
    }
}

impl DrawableOnDoc for VerticalSpaceTool {
    fn bounds_on_doc(&self, engine_view: &EngineView) -> Option<Aabb> {
        if matches!(self.state, ToolsState::Idle) {
            return None;
        }

        let viewport = engine_view.camera.viewport();

        let x = viewport.mins[0];
        let y = self.start_pos_y;
        let width = viewport.extents()[0];
        let height = self.pos_y - self.start_pos_y;
        let tool_bounds =
            Aabb::new_positive(Vector2::new(x, y), Vector2::new(x + width, y + height));

        Some(tool_bounds)
    }

    fn draw_on_doc(
        &self,
        cx: &mut piet_cairo::CairoRenderContext,
        engine_view: &EngineView,
    ) -> anyhow::Result<()> {
        cx.save().map_err(|e| anyhow::anyhow!("{e:?}"))?;

        let total_zoom = engine_view.camera.total_zoom();
        let viewport = engine_view.camera.viewport();
        let x = if let Some(limit_x) = self.limit_x {
            viewport.mins[0].max(limit_x.0)
        } else {
            viewport.mins[0]
        };
        let y = self.start_pos_y;
        let width = if let Some(limit_x) = self.limit_x {
            self.limit_x.unwrap().1 - viewport.mins[0].max(limit_x.0)
        } else {
            viewport.extents()[0]
        };
        let height = self.pos_y - self.start_pos_y;
        let tool_bounds =
            Aabb::new_positive(Vector2::new(x, y), Vector2::new(x + width, y + height));

        let tool_bounds_rect = kurbo::Rect::from_points(
            tool_bounds.mins.to_kurbo_point(),
            tool_bounds.maxs.to_kurbo_point(),
        );
        cx.fill(tool_bounds_rect, &Self::FILL_COLOR);

        let threshold_line =
            kurbo::Line::new(kurbo::Point::new(x, y), kurbo::Point::new(x + width, y));
        cx.stroke_styled(
            threshold_line,
            &Self::THRESHOLD_LINE_COLOR,
            Self::THRESHOLD_LINE_WIDTH / total_zoom,
            &piet::StrokeStyle::new().dash_pattern(&Self::THRESHOLD_LINE_DASH_PATTERN),
        );

        let offset_line = kurbo::Line::new(
            kurbo::Point::new(x, y + height),
            kurbo::Point::new(x + width, y + height),
        );
        cx.stroke(
            offset_line,
            &Self::OFFSET_LINE_COLOR,
            Self::OFFSET_LINE_WIDTH / total_zoom,
        );
        cx.restore().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;
    use crate::strokes::{ShapeStroke, Stroke};
    use approx::assert_relative_eq;
    use rnote_compose::Style;
    use rnote_compose::penpath::Element;
    use rnote_compose::shapes::{Line, Shape, Shapeable};
    use std::collections::HashSet;

    fn insert_line_stroke(engine: &mut Engine, y_start: f64, y_end: f64) -> StrokeKey {
        let stroke = Stroke::ShapeStroke(ShapeStroke::new(
            Shape::Line(Line {
                start: Vector2::new(50.0, y_start),
                end: Vector2::new(150.0, y_end),
            }),
            Style::default(),
        ));
        engine.store.insert_stroke(stroke, None)
    }

    fn down_event(x: f64, y: f64) -> PenEvent {
        PenEvent::Down {
            element: Element::new(Vector2::new(x, y), Element::PRESSURE_DEFAULT),
            modifier_keys: HashSet::new(),
        }
    }

    fn up_event(x: f64, y: f64) -> PenEvent {
        PenEvent::Up {
            element: Element::new(Vector2::new(x, y), Element::PRESSURE_DEFAULT),
            modifier_keys: HashSet::new(),
        }
    }

    fn handle_event(
        tool: &mut VerticalSpaceTool,
        engine: &mut Engine,
        event: PenEvent,
        now: Instant,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        #[cfg(feature = "ui")]
        let mut audioplayer = None;
        let mut config = engine.config.write();
        let mut engine_view = EngineViewMut {
            tasks_tx: engine.engine_tasks_tx(),
            config: &mut config,
            document: &mut engine.document,
            store: &mut engine.store,
            camera: &mut engine.camera,
            #[cfg(feature = "ui")]
            audioplayer: &mut audioplayer,
            animation: &mut engine.animation,
        };
        tool.handle_event(event, now, &mut engine_view)
    }

    #[test]
    fn snap_y_to_background_lines_patterns_and_edge_cases() {
        let mut bg = Background {
            pattern: PatternStyle::Grid,
            pattern_size: Vector2::new(32.0, 32.0),
            ..Default::default()
        };

        assert_relative_eq!(snap_y_to_background_lines(100.0, &bg).unwrap(), 96.0);
        assert_relative_eq!(snap_y_to_background_lines(150.0, &bg).unwrap(), 160.0);
        assert_relative_eq!(snap_y_to_background_lines(-30.0, &bg).unwrap(), -32.0);
        assert_relative_eq!(snap_y_to_background_lines(0.0, &bg).unwrap(), 0.0);

        let neg_zero_snapped = snap_y_to_background_lines(-1.0, &bg).unwrap();
        assert_eq!(neg_zero_snapped.to_bits(), 0.0_f64.to_bits());

        bg.pattern = PatternStyle::Lines;
        bg.pattern_size = Vector2::new(64.0, 24.0);
        assert_relative_eq!(snap_y_to_background_lines(35.0, &bg).unwrap(), 24.0);
        assert_relative_eq!(snap_y_to_background_lines(37.0, &bg).unwrap(), 48.0);
        assert_relative_eq!(snap_y_to_background_lines(-13.0, &bg).unwrap(), -24.0);

        for pattern in [
            PatternStyle::None,
            PatternStyle::Dots,
            PatternStyle::IsometricGrid,
            PatternStyle::IsometricDots,
        ] {
            bg.pattern = pattern;
            assert_eq!(snap_y_to_background_lines(100.0, &bg), None);
        }

        bg.pattern = PatternStyle::Grid;
        for invalid_spacing in [0.0, -8.0, f64::NAN, f64::INFINITY] {
            bg.pattern_size = Vector2::new(32.0, invalid_spacing);
            assert_eq!(snap_y_to_background_lines(100.0, &bg), None);
        }
    }

    #[test]
    fn vertical_space_snaps_start_and_end_to_grid_when_snap_positions_disabled() {
        let mut engine = Engine::default();
        engine.config.write().snap_positions = false;
        engine.document.config.background.pattern = PatternStyle::Grid;
        engine.document.config.background.pattern_size = Vector2::new(32.0, 32.0);

        let above_key = insert_line_stroke(&mut engine, 40.0, 50.0);
        let below_key = insert_line_stroke(&mut engine, 128.0, 160.0);
        let above_orig_y = engine
            .store
            .get_stroke_ref(above_key)
            .unwrap()
            .bounds()
            .mins[1];
        let below_orig_y = engine
            .store
            .get_stroke_ref(below_key)
            .unwrap()
            .bounds()
            .mins[1];

        let mut tool = VerticalSpaceTool::default();
        let now = Instant::now();

        let (res, _) = handle_event(&mut tool, &mut engine, down_event(50.0, 100.0), now);
        assert_eq!(res.progress, PenProgress::InProgress);
        assert_relative_eq!(tool.start_pos_y, 96.0);
        assert_relative_eq!(tool.pos_y, 96.0);

        let (res, _) = handle_event(&mut tool, &mut engine, down_event(50.0, 150.0), now);
        assert_eq!(res.progress, PenProgress::InProgress);
        assert_relative_eq!(tool.pos_y, 160.0);
        assert_relative_eq!(
            engine
                .store
                .get_stroke_ref(above_key)
                .unwrap()
                .bounds()
                .mins[1],
            above_orig_y
        );
        assert_relative_eq!(
            engine
                .store
                .get_stroke_ref(below_key)
                .unwrap()
                .bounds()
                .mins[1]
                - below_orig_y,
            64.0
        );

        let _ = handle_event(&mut tool, &mut engine, down_event(50.0, 105.0), now);
        assert_relative_eq!(tool.pos_y, 96.0);
        assert_relative_eq!(
            engine
                .store
                .get_stroke_ref(below_key)
                .unwrap()
                .bounds()
                .mins[1],
            below_orig_y
        );

        let _ = handle_event(&mut tool, &mut engine, down_event(50.0, 70.0), now);
        assert_relative_eq!(tool.pos_y, 64.0);
        assert_relative_eq!(
            engine
                .store
                .get_stroke_ref(below_key)
                .unwrap()
                .bounds()
                .mins[1]
                - below_orig_y,
            -32.0
        );

        let (res, _) = handle_event(&mut tool, &mut engine, up_event(50.0, 70.0), now);
        assert_eq!(res.progress, PenProgress::Finished);
        assert!(matches!(tool.state, ToolsState::Idle));
        assert_relative_eq!(tool.start_pos_y, 0.0);
        assert_relative_eq!(tool.pos_y, 0.0);
    }

    #[test]
    fn vertical_space_snaps_to_lines_with_small_spacing() {
        let mut engine = Engine::default();
        engine.config.write().snap_positions = false;
        engine.document.config.background.pattern = PatternStyle::Lines;
        engine.document.config.background.pattern_size = Vector2::new(32.0, 8.0);

        let below_key = insert_line_stroke(&mut engine, 128.0, 160.0);
        let below_orig_y = engine
            .store
            .get_stroke_ref(below_key)
            .unwrap()
            .bounds()
            .mins[1];

        let mut tool = VerticalSpaceTool::default();
        let now = Instant::now();

        let _ = handle_event(&mut tool, &mut engine, down_event(50.0, 99.0), now);
        assert_relative_eq!(tool.start_pos_y, 96.0);
        assert_relative_eq!(tool.pos_y, 96.0);

        let _ = handle_event(&mut tool, &mut engine, down_event(50.0, 104.0), now);
        assert_relative_eq!(tool.pos_y, 104.0);
        assert_relative_eq!(
            engine
                .store
                .get_stroke_ref(below_key)
                .unwrap()
                .bounds()
                .mins[1]
                - below_orig_y,
            8.0
        );

        let (res, _) = handle_event(&mut tool, &mut engine, up_event(50.0, 104.0), now);
        assert_eq!(res.progress, PenProgress::Finished);
    }

    #[test]
    fn vertical_space_does_not_snap_non_line_backgrounds_when_snap_positions_disabled() {
        for pattern in [PatternStyle::None, PatternStyle::Dots] {
            let mut engine = Engine::default();
            engine.config.write().snap_positions = false;
            engine.document.config.background.pattern = pattern;
            engine.document.config.background.pattern_size = Vector2::new(32.0, 32.0);

            let below_key = insert_line_stroke(&mut engine, 128.0, 160.0);
            let below_orig_y = engine
                .store
                .get_stroke_ref(below_key)
                .unwrap()
                .bounds()
                .mins[1];

            let mut tool = VerticalSpaceTool::default();
            let now = Instant::now();

            let _ = handle_event(&mut tool, &mut engine, down_event(50.0, 100.0), now);
            assert_relative_eq!(tool.start_pos_y, 100.0);
            assert_relative_eq!(tool.pos_y, 100.0);

            let _ = handle_event(&mut tool, &mut engine, down_event(50.0, 147.0), now);
            assert_relative_eq!(tool.pos_y, 147.0);
            assert_relative_eq!(
                engine
                    .store
                    .get_stroke_ref(below_key)
                    .unwrap()
                    .bounds()
                    .mins[1]
                    - below_orig_y,
                47.0
            );

            let (res, _) = handle_event(&mut tool, &mut engine, up_event(50.0, 147.0), now);
            assert_eq!(res.progress, PenProgress::Finished);
        }
    }
}
