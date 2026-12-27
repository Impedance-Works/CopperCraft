//! ComponentBodies6 and ShapeBasedComponentBodies6: extruded 3D bodies and model placements.
//! Same subrecord layout as regions (see [`super::regions`]): the properties carry the model
//! reference (`MODELID`, `MODEL.NAME`, rotations, `OVERALLHEIGHT`, `STANDOFFHEIGHT`) and the
//! outline is the body footprint.

use super::layer::Layer;
use super::prim::{Primitive, prim_type};
use super::props::PropRecord;
use super::regions::{OutlineView, Rigid, ShapeVertex, Vertex, patch_vertex, transform_outline, with_props};
use super::units::parse_length;

prim_type!(Body, super::prim::kind::BODY, 0, None);

impl Body {
    fn view(&self) -> OutlineView<'_> {
        OutlineView(self.main())
    }

    pub fn props(&self) -> PropRecord {
        self.view().props()
    }

    /// GUID of the embedded model in `Models/Data` (`MODELID`).
    pub fn model_id(&self) -> Option<String> {
        self.props().get("MODELID")
    }

    pub fn identifier(&self) -> Option<String> {
        self.props().get("IDENTIFIER")
    }

    /// `OVERALLHEIGHT` in Altium units.
    pub fn overall_height(&self) -> Option<i32> {
        parse_length(&self.props().get("OVERALLHEIGHT")?)
    }

    /// `STANDOFFHEIGHT` in Altium units.
    pub fn standoff_height(&self) -> Option<i32> {
        parse_length(&self.props().get("STANDOFFHEIGHT")?)
    }

    /// `MODEL.3D.ROTX/ROTY/ROTZ` in degrees.
    pub fn model_rotation(&self) -> Option<(f64, f64, f64)> {
        let p = self.props();
        Some((p.get_f64("MODEL.3D.ROTX")?, p.get_f64("MODEL.3D.ROTY")?, p.get_f64("MODEL.3D.ROTZ")?))
    }

    pub fn v7_layer(&self) -> Option<Layer> {
        Layer::from_v7_name(&self.props().get("V7_LAYER")?)
    }

    pub fn vertex_count(&self) -> usize {
        self.view().vertex_count()
    }

    pub fn outline(&self, shape_based: bool) -> Vec<Vertex> {
        self.view().vertices(shape_based)
    }

    pub fn shape_outline(&self) -> Vec<ShapeVertex> {
        self.view().shape_vertices()
    }

    pub fn set_vertex(&mut self, shape_based: bool, i: usize, x: f64, y: f64) -> bool {
        patch_vertex(self.0.sub_mut(0), shape_based, i, x, y)
    }

    /// Move the body outline rigidly, in place.
    pub fn transform(&mut self, shape_based: bool, m: &Rigid) {
        transform_outline(self.0.sub_mut(0), shape_based, m);
    }

    /// Replace the property string (model placement, heights, ...). Pairs keep their order.
    pub fn set_props(&mut self, props: &PropRecord) {
        let sub = with_props(self.0.sub(0), props);
        self.0.replace_sub(0, &sub);
    }
}
