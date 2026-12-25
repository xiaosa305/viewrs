use viewrs_core::Language;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Title,
    Empty,
    SwitchLanguage,
    DisabledSwitch,
    FontUnavailable,
    Fit,
    Actual,
    ZoomIn,
    ZoomOut,
    Background,
    Checkerboard,
    Black,
    White,
    Fullscreen,
    OnTop,
    Drop,
    Loading,
    Missing,
    ReadError,
    NoImages,
    Unsupported,
    TooLarge,
    DecodeError,
    Undo,
    Redo,
    Unsaved,
    Save,
    Discard,
    Cancel,
    Cancelled,
    Busy,
    EditFailed,
    Browse,
    Crop,
    ApplyCrop,
    Ratio,
    Free,
    Original,
    RotateRight,
    RotateLeft,
    FlipHorizontal,
    FlipVertical,
    Resize,
    PixelWidth,
    PixelHeight,
    LockRatio,
    Nearest,
    Bilinear,
    Bicubic,
    Lanczos3,
    Mosaic,
    Blur,
    Rectangle,
    Brush,
    BlockSize,
    BrushRadius,
    BlurRadius,
    InvalidSize,
    Apply,
    ScanError,
}

impl Key {
    pub const ALL: &[Self] = &[
        Self::Title,
        Self::Empty,
        Self::SwitchLanguage,
        Self::DisabledSwitch,
        Self::FontUnavailable,
        Self::Fit,
        Self::Actual,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::Background,
        Self::Checkerboard,
        Self::Black,
        Self::White,
        Self::Fullscreen,
        Self::OnTop,
        Self::Drop,
        Self::Loading,
        Self::Missing,
        Self::ReadError,
        Self::NoImages,
        Self::Unsupported,
        Self::TooLarge,
        Self::DecodeError,
        Self::Undo,
        Self::Redo,
        Self::Unsaved,
        Self::Save,
        Self::Discard,
        Self::Cancel,
        Self::Cancelled,
        Self::Busy,
        Self::EditFailed,
        Self::Browse,
        Self::Crop,
        Self::ApplyCrop,
        Self::Ratio,
        Self::Free,
        Self::Original,
        Self::RotateRight,
        Self::RotateLeft,
        Self::FlipHorizontal,
        Self::FlipVertical,
        Self::Resize,
        Self::PixelWidth,
        Self::PixelHeight,
        Self::LockRatio,
        Self::Nearest,
        Self::Bilinear,
        Self::Bicubic,
        Self::Lanczos3,
        Self::Mosaic,
        Self::Blur,
        Self::Rectangle,
        Self::Brush,
        Self::BlockSize,
        Self::BrushRadius,
        Self::BlurRadius,
        Self::InvalidSize,
        Self::Apply,
        Self::ScanError,
    ];
}

pub fn text(language: Language, key: Key) -> &'static str {
    let (zh, en) = match key {
        Key::Title => ("viewrs 图片查看器", "viewrs Image Viewer"),
        Key::Empty => (
            "拖入图片或文件夹开始浏览",
            "Drop an image or folder to start",
        ),
        Key::SwitchLanguage => ("English", "简体中文"),
        Key::DisabledSwitch => ("中文", "Chinese"),
        Key::FontUnavailable => ("未找到可用的中文字体", "Chinese font unavailable"),
        Key::Fit => ("适配窗口", "Fit"),
        Key::Actual => ("原始大小", "Actual size"),
        Key::ZoomIn => ("放大", "Zoom in"),
        Key::ZoomOut => ("缩小", "Zoom out"),
        Key::Background => ("切换背景", "Change background"),
        Key::Checkerboard => ("棋盘格", "Checkerboard"),
        Key::Black => ("黑色", "Black"),
        Key::White => ("白色", "White"),
        Key::Fullscreen => ("全屏", "Fullscreen"),
        Key::OnTop => ("置顶", "Always on top"),
        Key::Drop => ("松开以打开图片或文件夹", "Drop to open an image or folder"),
        Key::Loading => ("正在加载图片...", "Loading image..."),
        Key::Missing => ("找不到指定的路径", "Path not found"),
        Key::ReadError => ("无法读取文件或文件夹", "Cannot read file or folder"),
        Key::NoImages => (
            "文件夹中没有支持的图片",
            "No supported images in this folder",
        ),
        Key::Unsupported => ("不支持此图片格式", "Unsupported image format"),
        Key::TooLarge => (
            "图片超出尺寸或内存限制",
            "Image exceeds size or memory limits",
        ),
        Key::DecodeError => (
            "无法解码图片，文件可能已损坏",
            "Cannot decode image. File may be damaged.",
        ),
        Key::Undo => ("撤销", "Undo"),
        Key::Redo => ("重做", "Redo"),
        Key::Unsaved => ("是否保存对当前图片的更改？", "Save changes to this image?"),
        Key::Save => ("保存", "Save"),
        Key::Discard => ("放弃", "Discard"),
        Key::Cancel => ("取消", "Cancel"),
        Key::Cancelled => ("已取消", "Cancelled"),
        Key::Busy => ("正在处理...", "Processing..."),
        Key::EditFailed => ("操作失败", "Operation failed"),
        Key::Browse => ("浏览", "Browse"),
        Key::Crop => ("裁剪", "Crop"),
        Key::ApplyCrop => ("应用裁剪 (Enter)", "Apply crop (Enter)"),
        Key::Ratio => ("比例", "Ratio"),
        Key::Free => ("自由", "Free"),
        Key::Original => ("原比例", "Original"),
        Key::RotateRight => ("右转 90°", "Rotate right 90"),
        Key::RotateLeft => ("左转 90°", "Rotate left 90"),
        Key::FlipHorizontal => ("水平翻转", "Flip horizontal"),
        Key::FlipVertical => ("垂直翻转", "Flip vertical"),
        Key::Resize => ("调整大小", "Resize"),
        Key::PixelWidth => ("宽 (像素)", "Width (px)"),
        Key::PixelHeight => ("高 (像素)", "Height (px)"),
        Key::LockRatio => ("锁定比例", "Lock ratio"),
        Key::Nearest => ("最近邻", "Nearest"),
        Key::Bilinear => ("双线性", "Bilinear"),
        Key::Bicubic => ("双三次", "Bicubic"),
        Key::Lanczos3 => ("兰索斯 3", "Lanczos3"),
        Key::Mosaic => ("马赛克", "Mosaic"),
        Key::Blur => ("模糊", "Blur"),
        Key::Rectangle => ("矩形", "Rectangle"),
        Key::Brush => ("画笔", "Brush"),
        Key::BlockSize => ("块大小 (像素)", "Block size (px)"),
        Key::BrushRadius => ("画笔半径 (像素)", "Brush radius (px)"),
        Key::BlurRadius => ("模糊半径 (像素)", "Blur radius (px)"),
        Key::InvalidSize => ("尺寸超出限制", "Invalid size"),
        Key::Apply => ("应用", "Apply"),
        Key::ScanError => ("无法读取同目录的其他图片", "Cannot list neighboring images"),
    };
    match language {
        Language::ZhCn => zh,
        Language::EnUs => en,
    }
}

pub fn chinese_labels() -> Vec<&'static str> {
    Key::ALL
        .iter()
        .copied()
        .filter(|key| !matches!(key, Key::DisabledSwitch | Key::FontUnavailable))
        .flat_map(|key| [text(Language::ZhCn, key), text(Language::EnUs, key)])
        .filter(|label| !label.is_ascii())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_keys_are_unique_translated_and_visible_chinese_is_probed() {
        let labels = chinese_labels();
        for (i, &key) in Key::ALL.iter().enumerate() {
            assert!(!Key::ALL[..i].contains(&key));
            let zh = text(Language::ZhCn, key);
            let en = text(Language::EnUs, key);
            assert!(!zh.trim().is_empty() && !en.trim().is_empty());
            assert_ne!(zh, en);
            if !matches!(key, Key::DisabledSwitch | Key::FontUnavailable) {
                for label in [zh, en] {
                    assert!(label.is_ascii() || labels.contains(&label));
                }
            }
            if key != Key::SwitchLanguage {
                assert!(en.is_ascii());
            }
        }
    }
}
