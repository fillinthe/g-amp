//! Gamp's windows, drawn pixel for pixel from classic Winamp skins.
//! Pure drawing and hit-testing: no window system here, so every window
//! can be rendered and checked in tests.

pub mod beat_window;
pub mod eq_window;
pub mod font;
pub mod library_window;
pub mod llama;
pub mod frame;
pub mod info_window;
pub mod jump_window;
pub mod lang;
pub mod main_window;
pub mod menu;
pub mod playlist_window;
pub mod vis;

pub use frame::Frame;
