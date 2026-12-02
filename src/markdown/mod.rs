//! The Markdown dialect of SharePoint Knowledge Base pages.

mod model;
mod pandoc;
mod parse;
mod prose;
mod restyle;
mod serialize;
#[cfg(test)]
mod tests;

pub use model::*;
pub use pandoc::{
    API_VERSION as PANDOC_API_VERSION, About, ExportFormat, PictureFile, Place, about, pictures,
    places, to_pandoc,
};
pub use parse::{headings, merge_inlines as merge, parse};
pub use prose::prose;
pub use restyle::restyle_headings;
pub use serialize::serialize;

