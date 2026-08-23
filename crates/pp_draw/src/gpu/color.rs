//! Converting authored colors into the space the shaders work in.
//!
//! Every color attachment the renderer writes to is an sRGB view, so a shader's
//! output is *linear* light and the hardware encodes it on the way to memory.
//! Colors that come from a theme's hex, a CSS-style color picker, or an image
//! file are already sRGB-encoded, so they have to be decoded before they reach
//! a shader - otherwise the hardware encodes them a second time and everything
//! lands lighter and less saturated than it was authored.
//!
//! Textures get this for free by declaring an `...Srgb` format; values that
//! arrive as plain floats in a uniform have to be converted here.

/// Decodes one sRGB-encoded channel into linear light.
///
/// The inverse of the transfer function the hardware applies on write, so a
/// value round-trips back to exactly the byte it was authored as.
pub fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

/// Decodes an sRGB triple. Alpha is never encoded, so anything carrying one
/// converts its color channels and passes the alpha straight through.
pub fn srgb_to_linear_rgb(color: [f32; 3]) -> [f32; 3] {
    color.map(srgb_to_linear)
}
