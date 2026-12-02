//! 终端二维码渲染。
//!
//! 微信扫码登录的二维码由上游以 **JPEG 图片**（`mp.weixin.qq.com/cgi-bin/showqrcode`）
//! 下发，不能直接画到终端。这里用现成库两步走，不手写任何编码/解码：
//!
//! 1. [`image`] 解码 JPEG → 灰度图；
//! 2. [`rqrr`] 检测并解码二维码，取出其中的 URL 文本；
//! 3. [`qrcode`] 用该文本**重新编码**并渲染为终端半块字符（`Dense1x2`），
//!    得到规整、可直接用手机扫的方块图。
//!
//! 重新编码而非直接点阵缩放，是因为微信二维码中间带 logo，直接缩放会糊。

/// 把二维码图片（JPEG/PNG 字节）解码出其中的文本内容。
///
/// 失败（解码不出、没有二维码）返回 `None`，由调用方决定是否回退到「下载图片」。
pub fn decode_qr_text(bytes: &[u8]) -> Option<String> {
    let img = image::load_from_memory(bytes).ok()?;
    let luma = img.to_luma8();
    let (w, h) = luma.dimensions();
    let mut prep = rqrr::PreparedImage::prepare_from_greyscale(w as usize, h as usize, |x, y| {
        luma.get_pixel(x as u32, y as u32).0[0]
    });
    for grid in prep.detect_grids() {
        if let Ok((_meta, content)) = grid.decode() {
            let content = content.trim().to_string();
            if !content.is_empty() {
                return Some(content);
            }
        }
    }
    None
}

/// 把一段文本重新编码为二维码，渲染成终端半块字符图（每字符 2 行，纵向压缩一半）。
pub fn render_terminal(content: &str) -> Option<String> {
    let code =
        qrcode::QrCode::with_error_correction_level(content.as_bytes(), qrcode::EcLevel::M).ok()?;
    Some(
        code.render::<qrcode::render::unicode::Dense1x2>()
            .quiet_zone(true)
            .module_dimensions(1, 1)
            .build(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用 `qrcode` 生成一张 PNG，再走 `decode_qr_text` 解码，验证整条链路。
    #[test]
    fn 编码成图再解码回文本() {
        let content = "http://weixin.qq.com/q/02AbCdEfGhIjKlMnOpQrStUv";
        let code =
            qrcode::QrCode::with_error_correction_level(content.as_bytes(), qrcode::EcLevel::M)
                .expect("编码");
        let w = code.width() as u32;
        let colors = code.to_colors();
        let (scale, quiet) = (8u32, 4u32);
        let dim = (w + 2 * quiet) * scale;
        let mut img = image::GrayImage::from_pixel(dim, dim, image::Luma([255u8]));
        for y in 0..w {
            for x in 0..w {
                if colors[(y * w + x) as usize] == qrcode::Color::Dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let px = (x + quiet) * scale + dx;
                            let py = (y + quiet) * scale + dy;
                            img.put_pixel(px, py, image::Luma([0u8]));
                        }
                    }
                }
            }
        }
        let mut buf = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .expect("写 PNG");
        assert_eq!(decode_qr_text(&buf).as_deref(), Some(content));
    }

    #[test]
    fn 终端渲染含方块字符() {
        let s = render_terminal("hello-ofm").expect("渲染");
        assert!(s.contains('█') || s.contains('▀') || s.contains('▄'));
    }
}
