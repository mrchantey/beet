//! Stills and storyboards, a picture's eyes: the values of its timeline at
//! an instant written into its scene and the picture drawn to pixels.
mod still_renderer;
mod storyboard;
pub use still_renderer::*;
pub use storyboard::*;
#[cfg(test)]
mod test;
