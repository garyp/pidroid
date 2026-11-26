//! The UI's value types.

use crate::surfaces::{StoredSurface, SurfaceInput};

/// A surface pinned to Home, in Home order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSurface {
    pub id: String,
    pub catalog_id: String,
    /// A JSON array of A2UI v1.0 components.
    pub components_json: String,
    /// A JSON object: the surface's data model.
    pub data_json: String,
}

/// A surface the user pins ([`crate::app::App::pin_surface`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSurfaceInput {
    pub catalog_id: String,
    pub components_json: String,
    pub data_json: String,
}

impl From<StoredSurface> for UiSurface {
    fn from(s: StoredSurface) -> Self {
        Self {
            id: s.id,
            catalog_id: s.catalog_id,
            components_json: s.components_json,
            data_json: s.data_json,
        }
    }
}

impl From<UiSurfaceInput> for SurfaceInput {
    fn from(s: UiSurfaceInput) -> Self {
        Self {
            catalog_id: s.catalog_id,
            components_json: s.components_json,
            data_json: s.data_json,
        }
    }
}
