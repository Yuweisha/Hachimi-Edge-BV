use android_logger::FilterBuilder;

use crate::core::log as core_log;

pub fn install_panic_hook() {
    // Rust panic 默认写 stderr，Android 上 stderr 不进 logcat。
    // 装个 hook 把位置和消息用 log 打出来，否则只能看到 SIGABRT。
    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_owned());
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_owned()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic>".to_owned()
        };
        log::error!("[PANIC] at {} :: {}", loc, msg);
    }));
}

pub fn init(filter_level: log::LevelFilter, file_logging: bool) {
    if file_logging {
        let mut path = super::utils::get_game_dir();
        path.push("hachimi.log");
        if core_log::init_file_logger(path, filter_level) {
            return;
        }
    }

    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(filter_level)
            .with_filter(
                FilterBuilder::new()
                    .filter_level(filter_level)
                    .filter_module("sqlparser", log::LevelFilter::Off) // annoying
                    .build()
            )
            .with_tag("Hachimi")
    );
}
