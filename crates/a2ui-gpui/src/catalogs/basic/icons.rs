use a2ui_core::validate_svg_path;
use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::Icon;

#[must_use]
pub fn map_basic_icon_name(name: &str) -> LucideIcon {
    match name {
        "accountCircle" => LucideIcon::CircleUser,
        "add" => LucideIcon::Plus,
        "arrowBack" => LucideIcon::ArrowLeft,
        "arrowForward" => LucideIcon::ArrowRight,
        "attachFile" => LucideIcon::Paperclip,
        "calendarToday" => LucideIcon::Calendar,
        "call" | "phone" => LucideIcon::Phone,
        "camera" => LucideIcon::Camera,
        "check" => LucideIcon::Check,
        "close" => LucideIcon::X,
        "delete" => LucideIcon::Trash,
        "download" => LucideIcon::Download,
        "edit" => LucideIcon::Pencil,
        "event" => LucideIcon::CalendarDays,
        "error" => LucideIcon::CircleAlert,
        "fastForward" => LucideIcon::FastForward,
        "favorite" => LucideIcon::Heart,
        "favoriteOff" => LucideIcon::HeartOff,
        "folder" => LucideIcon::Folder,
        "help" => LucideIcon::CircleQuestionMark,
        "home" => LucideIcon::House,
        "info" => LucideIcon::Info,
        "locationOn" => LucideIcon::MapPin,
        "lock" => LucideIcon::Lock,
        "lockOpen" => LucideIcon::LockOpen,
        "mail" => LucideIcon::Mail,
        "menu" => LucideIcon::Menu,
        "moreVert" => LucideIcon::EllipsisVertical,
        "moreHoriz" => LucideIcon::Ellipsis,
        "notificationsOff" => LucideIcon::BellOff,
        "notifications" => LucideIcon::Bell,
        "pause" => LucideIcon::Pause,
        "payment" => LucideIcon::CreditCard,
        "person" => LucideIcon::User,
        "photo" => LucideIcon::Image,
        "play" => LucideIcon::Play,
        "print" => LucideIcon::Printer,
        "refresh" => LucideIcon::RefreshCw,
        "rewind" => LucideIcon::Rewind,
        "search" => LucideIcon::Search,
        "send" => LucideIcon::Send,
        "settings" => LucideIcon::Settings,
        "share" => LucideIcon::Share2,
        "shoppingCart" => LucideIcon::ShoppingCart,
        "skipNext" => LucideIcon::SkipForward,
        "skipPrevious" => LucideIcon::SkipBack,
        "star" | "starHalf" => LucideIcon::Star,
        "starOff" => LucideIcon::StarOff,
        "stop" => LucideIcon::Square,
        "upload" => LucideIcon::Upload,
        "visibility" => LucideIcon::Eye,
        "visibilityOff" => LucideIcon::EyeOff,
        "volumeDown" => LucideIcon::Volume1,
        "volumeMute" => LucideIcon::Volume,
        "volumeOff" => LucideIcon::VolumeX,
        "volumeUp" => LucideIcon::Volume2,
        "warning" => LucideIcon::TriangleAlert,
        _ => LucideIcon::Info,
    }
}

#[must_use]
pub fn icon_from_svg_path(d: &str) -> Icon {
    if validate_svg_path(d).is_err() {
        return Icon::new(LucideIcon::TriangleAlert);
    }
    let escaped = d.replace('"', "").replace(['<', '>'], "");
    let svg_doc = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"{escaped}\"/></svg>"
    );
    Icon::default().data(svg_doc.as_bytes())
}
