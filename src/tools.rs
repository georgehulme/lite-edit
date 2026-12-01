//! The tool set (DESIGN.md §6): tools grouped into trays, each with a keyboard shortcut.

use gpui::{App, Global, KeyBinding};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tray {
    Survey,
    Masonry,
    Joinery,
    Measure,
    Strata,
}

impl Tray {
    pub const ALL: [Self; 5] = [
        Self::Survey,
        Self::Masonry,
        Self::Joinery,
        Self::Measure,
        Self::Strata,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Survey => "Survey",
            Self::Masonry => "Masonry",
            Self::Joinery => "Joinery",
            Self::Measure => "Measure",
            Self::Strata => "Strata",
        }
    }

    pub fn tools(self) -> impl Iterator<Item = Tool> {
        Tool::ALL
            .into_iter()
            .filter(move |tool| tool.tray() == self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    BoxMarquee,
    MagicSelect,
    Eyedropper,
    OrbitPan,
    Place,
    Brush,
    Fill,
    Replace,
    Erase,
    Move,
    CopyPaste,
    Rotate,
    Mirror,
    Array,
    Ruler,
    Protractor,
    BoundingInfo,
    LayerSlice,
    LayerIsolate,
    XRay,
}

impl Tool {
    pub const ALL: [Self; 21] = [
        Self::Select,
        Self::BoxMarquee,
        Self::MagicSelect,
        Self::Eyedropper,
        Self::OrbitPan,
        Self::Place,
        Self::Brush,
        Self::Fill,
        Self::Replace,
        Self::Erase,
        Self::Move,
        Self::CopyPaste,
        Self::Rotate,
        Self::Mirror,
        Self::Array,
        Self::Ruler,
        Self::Protractor,
        Self::BoundingInfo,
        Self::LayerSlice,
        Self::LayerIsolate,
        Self::XRay,
    ];

    pub const fn tray(self) -> Tray {
        match self {
            Self::Select
            | Self::BoxMarquee
            | Self::MagicSelect
            | Self::Eyedropper
            | Self::OrbitPan => Tray::Survey,
            Self::Place | Self::Brush | Self::Fill | Self::Replace | Self::Erase => Tray::Masonry,
            Self::Move | Self::CopyPaste | Self::Rotate | Self::Mirror | Self::Array => {
                Tray::Joinery
            }
            Self::Ruler | Self::Protractor | Self::BoundingInfo => Tray::Measure,
            Self::LayerSlice | Self::LayerIsolate | Self::XRay => Tray::Strata,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::BoxMarquee => "Box Marquee",
            Self::MagicSelect => "Magic Select",
            Self::Eyedropper => "Eyedropper",
            Self::OrbitPan => "Orbit / Pan",
            Self::Place => "Place",
            Self::Brush => "Brush",
            Self::Fill => "Fill",
            Self::Replace => "Replace",
            Self::Erase => "Erase",
            Self::Move => "Move",
            Self::CopyPaste => "Copy / Paste",
            Self::Rotate => "Rotate",
            Self::Mirror => "Mirror",
            Self::Array => "Array",
            Self::Ruler => "Ruler",
            Self::Protractor => "Protractor",
            Self::BoundingInfo => "Bounding Info",
            Self::LayerSlice => "Layer Slice",
            Self::LayerIsolate => "Layer Isolate",
            Self::XRay => "X-ray",
        }
    }

    /// Single-key shortcut, as gpui keystroke text.
    pub const fn shortcut(self) -> &'static str {
        match self {
            Self::Select => "v",
            Self::BoxMarquee => "m",
            Self::MagicSelect => "w",
            Self::Eyedropper => "i",
            Self::OrbitPan => "o",
            Self::Place => "p",
            Self::Brush => "b",
            Self::Fill => "g",
            Self::Replace => "h",
            Self::Erase => "e",
            Self::Move => "t",
            Self::CopyPaste => "c",
            Self::Rotate => "r",
            Self::Mirror => "k",
            Self::Array => "a",
            Self::Ruler => "u",
            Self::Protractor => "n",
            Self::BoundingInfo => "j",
            Self::LayerSlice => "l",
            Self::LayerIsolate => "y",
            Self::XRay => "x",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::Select => "icons/select.svg",
            Self::BoxMarquee => "icons/marquee.svg",
            Self::MagicSelect => "icons/magic-select.svg",
            Self::Eyedropper => "icons/eyedropper.svg",
            Self::OrbitPan => "icons/orbit.svg",
            Self::Place => "icons/place.svg",
            Self::Brush => "icons/brush.svg",
            Self::Fill => "icons/fill.svg",
            Self::Replace => "icons/replace.svg",
            Self::Erase => "icons/erase.svg",
            Self::Move => "icons/move.svg",
            Self::CopyPaste => "icons/copy.svg",
            Self::Rotate => "icons/rotate.svg",
            Self::Mirror => "icons/mirror.svg",
            Self::Array => "icons/array.svg",
            Self::Ruler => "icons/ruler.svg",
            Self::Protractor => "icons/protractor.svg",
            Self::BoundingInfo => "icons/bounds.svg",
            Self::LayerSlice => "icons/layer-slice.svg",
            Self::LayerIsolate => "icons/layer-isolate.svg",
            Self::XRay => "icons/x-ray.svg",
        }
    }
}

/// The active tool, shared by the quill rack, the marginalia and the plate.
pub struct ActiveTool(pub Tool);

impl Global for ActiveTool {}

mod actions {
    #![allow(
        clippy::derive_partial_eq_without_eq,
        reason = "generated by gpui's actions! macro"
    )]
    gpui::actions!(
        tools,
        [
            SelectTool,
            BoxMarqueeTool,
            MagicSelectTool,
            EyedropperTool,
            OrbitPanTool,
            PlaceTool,
            BrushTool,
            FillTool,
            ReplaceTool,
            EraseTool,
            MoveTool,
            CopyPasteTool,
            RotateTool,
            MirrorTool,
            ArrayTool,
            RulerTool,
            ProtractorTool,
            BoundingInfoTool,
            LayerSliceTool,
            LayerIsolateTool,
            XRayTool,
        ]
    );
}
pub use actions::*;

/// Context in which tool shortcuts apply: the folio, outside text inputs.
pub const KEY_CONTEXT: &str = "Folio";

pub fn init(cx: &mut App) {
    cx.set_global(ActiveTool(Tool::Select));
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(Tool::Select.shortcut(), SelectTool, context),
        KeyBinding::new(Tool::BoxMarquee.shortcut(), BoxMarqueeTool, context),
        KeyBinding::new(Tool::MagicSelect.shortcut(), MagicSelectTool, context),
        KeyBinding::new(Tool::Eyedropper.shortcut(), EyedropperTool, context),
        KeyBinding::new(Tool::OrbitPan.shortcut(), OrbitPanTool, context),
        KeyBinding::new(Tool::Place.shortcut(), PlaceTool, context),
        KeyBinding::new(Tool::Brush.shortcut(), BrushTool, context),
        KeyBinding::new(Tool::Fill.shortcut(), FillTool, context),
        KeyBinding::new(Tool::Replace.shortcut(), ReplaceTool, context),
        KeyBinding::new(Tool::Erase.shortcut(), EraseTool, context),
        KeyBinding::new(Tool::Move.shortcut(), MoveTool, context),
        KeyBinding::new(Tool::CopyPaste.shortcut(), CopyPasteTool, context),
        KeyBinding::new(Tool::Rotate.shortcut(), RotateTool, context),
        KeyBinding::new(Tool::Mirror.shortcut(), MirrorTool, context),
        KeyBinding::new(Tool::Array.shortcut(), ArrayTool, context),
        KeyBinding::new(Tool::Ruler.shortcut(), RulerTool, context),
        KeyBinding::new(Tool::Protractor.shortcut(), ProtractorTool, context),
        KeyBinding::new(Tool::BoundingInfo.shortcut(), BoundingInfoTool, context),
        KeyBinding::new(Tool::LayerSlice.shortcut(), LayerSliceTool, context),
        KeyBinding::new(Tool::LayerIsolate.shortcut(), LayerIsolateTool, context),
        KeyBinding::new(Tool::XRay.shortcut(), XRayTool, context),
    ]);
    on::<SelectTool>(cx, Tool::Select);
    on::<BoxMarqueeTool>(cx, Tool::BoxMarquee);
    on::<MagicSelectTool>(cx, Tool::MagicSelect);
    on::<EyedropperTool>(cx, Tool::Eyedropper);
    on::<OrbitPanTool>(cx, Tool::OrbitPan);
    on::<PlaceTool>(cx, Tool::Place);
    on::<BrushTool>(cx, Tool::Brush);
    on::<FillTool>(cx, Tool::Fill);
    on::<ReplaceTool>(cx, Tool::Replace);
    on::<EraseTool>(cx, Tool::Erase);
    on::<MoveTool>(cx, Tool::Move);
    on::<CopyPasteTool>(cx, Tool::CopyPaste);
    on::<RotateTool>(cx, Tool::Rotate);
    on::<MirrorTool>(cx, Tool::Mirror);
    on::<ArrayTool>(cx, Tool::Array);
    on::<RulerTool>(cx, Tool::Ruler);
    on::<ProtractorTool>(cx, Tool::Protractor);
    on::<BoundingInfoTool>(cx, Tool::BoundingInfo);
    on::<LayerSliceTool>(cx, Tool::LayerSlice);
    on::<LayerIsolateTool>(cx, Tool::LayerIsolate);
    on::<XRayTool>(cx, Tool::XRay);
}

/// Makes `tool` active and redraws.
pub fn activate(tool: Tool, cx: &mut App) {
    cx.set_global(ActiveTool(tool));
    cx.refresh_windows();
}

fn on<A: gpui::Action>(cx: &mut App, tool: Tool) {
    cx.on_action(move |_: &A, cx| activate(tool, cx));
}
