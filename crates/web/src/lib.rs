#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod anim;
pub mod css;
pub mod dom;
pub mod encoding;
pub mod forms;
pub mod frames;
pub mod html;
pub mod layout;
pub mod netdiag;
pub mod reflow;
pub mod url;
#[cfg(feature = "js")]
pub mod script;
#[cfg(feature = "render")]
pub mod render;
#[cfg(feature = "render")]
pub use webly_paint as paint;
