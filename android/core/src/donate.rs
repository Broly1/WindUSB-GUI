// Donation data, same as the desktop's donate.rs, plus the Pix QR code as a
// module matrix for the Kotlin UI to draw.

use qrcode::QrCode;

pub const PAYPAL_URL: &str = "https://www.paypal.com/paypalme/bmacffe";

/// Static Pix code ("Pix copia e cola"): random key, no fixed amount.
pub const PIX_CODE: &str = "00020126990014BR.GOV.BCB.PIX0136db63b95a-3189-4f4f-b8b1-944775a630d80237Muito obrigado por apoiar o projeto!!5204000053039865802BR5920ELIERMI CUNHA JUNIOR6008SOBRALIA62070503***6304F396";

/// QR modules row by row, 1 = dark. The side length is sqrt(len).
pub fn qr_modules(text: &str) -> Vec<u8> {
    match QrCode::new(text) {
        Ok(code) => code
            .to_colors()
            .iter()
            .map(|c| u8::from(*c == qrcode::Color::Dark))
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pix_qr_is_square() {
        let m = super::qr_modules(super::PIX_CODE);
        let w = (m.len() as f64).sqrt() as usize;
        assert!(w > 20);
        assert_eq!(w * w, m.len());
    }
}
