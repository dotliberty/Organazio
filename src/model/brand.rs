//! Метрики bitmap-слов и накладного знака без Win32 и изменения компоновки.
use super::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BitmapMetrics {
    pub left: i32,
    pub top: i32,
    pub cx: i32,
    pub cy: i32,
}

pub fn bitmap_metrics(rect: Rect, dpi: u32, columns: i32) -> BitmapMetrics {
    let dpi = dpi.max(96) as i32;
    let columns = columns.max(1);
    let stroke = (dpi / 96).max(1);
    let cx = (7 * dpi / 96)
        .min((rect.width() - 2 * stroke) / columns)
        .max(1);
    let cy = (6 * dpi / 96).min((rect.height() - 2 * stroke) / 7).max(1);
    BitmapMetrics {
        left: rect.left + (rect.width() - columns * cx) / 2,
        top: rect.top + (rect.height() - 7 * cy) / 2,
        cx,
        cy,
    }
}

/// Вход — прежняя декоративная область справа от букв. Метрики слова не меняются.
pub fn pi_overlay(reserved: Rect) -> Rect {
    let cx = (reserved.width() / 7).max(1);
    let cy = (reserved.height() / 7).max(1);
    let unit = cx.min(cy);
    let right_o = reserved.left - cx;
    let bottom_o = reserved.top + 6 * cy;
    Rect {
        left: right_o - 3 * unit,
        top: bottom_o - 3 * unit,
        right: right_o + unit,
        bottom: bottom_o + unit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_wordmark_coordinates_are_preserved() {
        assert_eq!(
            bitmap_metrics(
                Rect {
                    left: 10,
                    top: 20,
                    right: 370,
                    bottom: 92
                },
                96,
                52
            ),
            BitmapMetrics {
                left: 34,
                top: 35,
                cx: 6,
                cy: 6
            }
        );
    }

    #[test]
    fn pi_overlaps_last_o_without_changing_original_metrics_or_line_height() {
        for dpi in [96, 144, 192, 288] {
            for (w, h) in [(360, 72), (156, 23), (720, 144)] {
                let rect = Rect {
                    left: 10,
                    top: 20,
                    right: 10 + w,
                    bottom: 20 + h,
                };
                let before = bitmap_metrics(rect, dpi, 52);
                let reserved = Rect {
                    left: before.left + 45 * before.cx,
                    right: before.left + 52 * before.cx,
                    top: before.top,
                    bottom: before.top + 7 * before.cy,
                };
                let badge = pi_overlay(reserved);
                let right_o = before.left + 44 * before.cx;
                let bottom_o = before.top + 6 * before.cy;
                assert!(badge.left < right_o && badge.right > right_o);
                assert!(badge.top < bottom_o && badge.bottom > bottom_o);
                assert_eq!(badge.width(), badge.height());
                assert!(badge.bottom <= reserved.bottom);
                assert_eq!(before, bitmap_metrics(rect, dpi, 52));
            }
        }
    }
}
