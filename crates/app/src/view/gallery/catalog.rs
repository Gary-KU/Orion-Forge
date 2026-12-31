//! Search and navigation use the very same cards as a category, so changing a
//! search result needs neither a second draft nor a duplicate event handler.
use super::Theme;
use crate::appearance::Face;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Card {
    Themes,
    Scenery,
    Selection,
    Master,
    Cues,
    Beds,
    #[cfg(windows)]
    Music,
    Timer,
    Workspace,
    Animation,
    Weather,
    TerminalType,
    Terminal,
    Logs,
    EditorType,
    Editor,
    Shortcuts,
    Shell,
    Index,
    Config,
    Diagnostics,
    Updates,
    Contact,
}

use Card::*;

pub(super) struct Category {
    pub id: usize,
    pub glyph: &'static str,
    pub title: &'static str,
    pub scroll_id: &'static str,
    pub cards: &'static [Card],
}

// IDs are stable: page 2 and the log editor have their own text input mode.
macro_rules! categories {
    ($( $(#[$attr:meta])* $id:literal, $glyph:literal, $title:literal, [$($item:ident),+]; )+) => {
        pub(crate) const PAGE_ORDER: &[usize] = &[$($(#[$attr])* $id),+];
        pub(super) const CATEGORIES: &[Category] = &[
            $($(#[$attr])* Category { id: $id, scroll_id: concat!("settings-page-", stringify!($id)), glyph: $glyph, title: $title, cards: &[$($item),+] }),+
        ];
    }
}

categories! {
    0, "sliders", "外观", [Themes, Scenery, Selection];
    1, "layout", "界面与布局", [Workspace];
    8, "step", "动态效果", [Animation, Weather];
    3, "terminal", "终端", [TerminalType, Terminal, Logs];
    4, "code", "编辑器", [EditorType, Editor];
    5, "cloud", "连接与远程", [Shell, Index];
    #[cfg(windows)] 7, "play", "声音", [Timer, Master, Beds, Music, Cues];
    2, "bolt", "快捷键", [Shortcuts];
    6, "logo", "关于", [Updates, Config, Diagnostics, Contact];
}

impl Category {
    pub fn matches(&self, query: &str, card: Card) -> bool {
        query.split_whitespace().all(|word| {
            self.title.contains(word)
                || card.tags().contains(word)
                || match card {
                    Themes => Theme::ALL.iter().any(|t| {
                        t.title().contains(word) || t.name().to_ascii_lowercase().contains(word)
                    }),
                    TerminalType | EditorType => {
                        let word = word.to_ascii_lowercase();
                        Face::FAMILIES
                            .iter()
                            .any(|s| s.to_ascii_lowercase().contains(&word))
                            || "自定义字体 custom font".contains(&word)
                    }
                    _ => false,
                }
        })
    }
}

impl Card {
    fn tags(self) -> &'static str {
        match self {
            Themes => "颜色主题 主题 色彩 配色 颜色 深色 浅色 经典黑 theme",
            Selection => "选区颜色 选区 框选 选中 文字 文本 字体 颜色 背景 高亮 selection",
            // Selection is rendered by its own card below.
            Scenery => {
                "背景与材质 内置壁纸 还原背景 自定义背景 自定义图片 本地图片 壁纸 png jpeg 纯色 北境 雾林 峡湾 沙丘 壁纸遮罩 清透 均衡 护眼 磨砂效果 玻璃 glass 透明度 可见度"
            }
            Animation => "界面过渡 动画强度 过渡 减少 标准 细腻 缓动 切换 motion",
            Weather => {
                "长命令完成时的天气反馈 启用长命令天气反馈 天气反馈 长命令 命令成功 命令失败 成功 失败 预览极光 预览遮云 遮云 云层 weather"
            }
            Master => "音量 总音量 一键静音 静音 volume mute",
            Cues => {
                "提示音 音色 木琴 毛毡木琴 松木溪石 长命令 长命令成功 长命令失败 成功 失败 试听 chime"
            }
            Beds => {
                "自然音效 自然声 音量 氛围 声景 白噪音 林间微风 小雨 溪流 壁炉 峡湾夜 试听 volume"
            }
            #[cfg(windows)]
            Music => {
                "音乐 音效 歌曲 本地 曲库 音量 volume 随机播放 随机 播放 白噪音 白噪声 minecraft 音乐音量 白噪声音量"
            }
            Timer => "番茄钟 番茄 计时器 25 分钟 50 专注 休息 自定义 专注伴音 伴音 时长 pomodoro",
            Workspace => {
                "标签与面板 启动与恢复 标签栏样式 圆角滑轨 极简线条 显示标签编号 标签编号 默认显示左侧栏 左侧栏宽度 右侧面板 收起 快捷键 会话 显示状态栏 紧凑侧栏 首页插图 启动引导 窗口大小 恢复上次工作区 分屏 sidebar tab 标签 侧栏"
            }
            TerminalType | EditorType => "字体 字号 行高 还原字体 还原 紧凑 缩放 自定义 font",
            Terminal => {
                "启动与显示 默认 shell cmd powershell git bash wsl 跟随欢迎设置 光标 竖线 方块 下划线 回滚行数 历史 选中后自动复制 选中自动复制 右键粘贴 显示终端行号 行号 终端行号 显示终端时间戳 时间戳"
            }
            Logs => {
                "高亮与日志 高亮规则 规则颜色 日志文件时间戳 日志目录 源码位置 纯文本 级别 ok info 关键词 颜色 规则 正则 串口自动记录 行时间戳 ssh error warn ipv4 关键词高亮 串口会话"
            }
            Editor => {
                "缩进与换行 tab 宽度 使用空格缩进 空格 制表符 按文件类型缩进 文件类型缩进 内核 设备树 自动缩进 显示行号 行号 显示代码缩略图 缩略图 minimap 代码折叠 折叠 folding 缩进参考线 彩色括号高亮 括号 默认换行符 换行符 自动换行 crlf 文件栏自动定位 自动定位 定位 展开 同步 reveal aosp mtk rk 路径提示"
            }
            Shortcuts => "按键 绑定 搜索命令 键盘 快捷方式 hotkeys ctrl",
            Shell => {
                "集成 bash ssh ft 启用命令 底部 终端 远程文件 快速原位保存 ft 以独立标签打开 独立标签 分屏 备份 核对目录 复制启用命令"
            }
            Index => {
                "代码索引 远端开发工具 远端工具 本地代码索引 编译库 compile_commands compdb aosp kernel 代理 授权 权限 语义跳转 大纲 部署 探测 clangd ctags jdtls jdk java forge-remote-agent"
            }
            Config => "配置目录 toml forgeterm.toml 配置文件",
            Diagnostics => {
                "开发者诊断与 mcp 诊断 管道 pipe socket 模拟点击 按键 控制 只读 截图 diag cli 诊断通道 命名管道 unix 复制管道路径 mcp 脱敏"
            }
            Updates => {
                "版本 自动检查更新 发布页 下载 安装 私有发布 github cli forgeterm 访问私有发布"
            }
            Contact => {
                "反馈与支持 支持 提交问题 写邮件 远程诊断 导出脱敏诊断 日志 diagnostics 问题反馈 邮件反馈 邮箱 地址 github issues"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CATEGORIES, Card, PAGE_ORDER};

    fn results(query: &str) -> Vec<Card> {
        let query = query.to_ascii_lowercase();
        let query = query.as_str();
        CATEGORIES
            .iter()
            .flat_map(|c| {
                c.cards
                    .iter()
                    .copied()
                    .filter(move |&card| c.matches(query, card))
            })
            .collect()
    }

    #[test]
    fn navigation_ids_and_setting_owners_are_unique() {
        for (i, category) in CATEGORIES.iter().enumerate() {
            for peer in &CATEGORIES[..i] {
                assert_ne!(category.id, peer.id);
                assert!(category.cards.iter().all(|card| !peer.cards.contains(card)));
            }
        }
    }

    #[test]
    fn search_uses_matching_cards_and_respects_category_qualifiers() {
        assert_eq!(results("字号"), [Card::TerminalType, Card::EditorType]);
        assert_eq!(results("字号 终端"), [Card::TerminalType]);
        assert_eq!(results("Tab"), [Card::Workspace, Card::Editor]);
        assert_eq!(results("Tab 编辑器"), [Card::Editor]);
        assert_eq!(results("sidebar"), [Card::Workspace]);
        assert_eq!(results("toml"), [Card::Config]);
        assert_eq!(results("forgeterm.toml"), [Card::Config]);
        assert_eq!(results("关于 配置文件"), [Card::Config]);
        assert_eq!(results("终端行号"), [Card::Terminal]);
        assert_eq!(results("行号"), [Card::Terminal, Card::Editor]);
        assert_eq!(results("时间戳"), [Card::Terminal, Card::Logs]);
        assert_eq!(results("底部 ssh"), [Card::Shell]);
        assert_eq!(results("远程文件"), [Card::Shell]);
        assert!(results("开发模式").is_empty());
        assert!(results("打开方式").is_empty());
        assert_eq!(results("极光"), [Card::Weather]);
        assert_eq!(results("动态效果 动画"), [Card::Animation]);
        assert_eq!(results("外观 磨砂"), [Card::Scenery]);
        assert_eq!(results("遮罩"), [Card::Scenery]);
        assert_eq!(results("工作区"), [Card::Workspace]);
        assert_eq!(results("界面与布局"), [Card::Workspace]);
        assert_eq!(results("自定义背景"), [Card::Scenery]);
        assert_eq!(results("壁纸"), [Card::Scenery]);
        assert_eq!(results("炭黑"), [Card::Themes]);
        assert_eq!(results("clangD"), [Card::Index]);
        assert_eq!(results("回滚"), [Card::Terminal]);
        assert_eq!(results("快捷键"), [Card::Workspace, Card::Shortcuts]);
        #[cfg(windows)]
        {
            assert_eq!(results("提示音"), [Card::Cues]);
            assert_eq!(results("木琴"), [Card::Cues]);
            assert_eq!(results("minecraft"), [Card::Music]);
            assert_eq!(results("自然声"), [Card::Beds]);
            assert_eq!(results("volume"), [Card::Master, Card::Beds, Card::Music]);
            assert_eq!(results("mute"), [Card::Master]);
            assert_eq!(results("pomodoro"), [Card::Timer]);
            assert_eq!(results("番茄"), [Card::Timer]);
        }
        assert_eq!(results("现代暗"), [Card::Themes]);
        assert_eq!(results("modern dark"), [Card::Themes]);
        assert_eq!(results("经典黑"), [Card::Themes]);
        assert_eq!(results("石墨"), [Card::Themes]);
        assert!(results("无此设置").is_empty());
        assert_eq!(
            results(" ").len(),
            CATEGORIES.iter().map(|s| s.cards.len()).sum::<usize>()
        );
        assert!(
            CATEGORIES
                .iter()
                .map(|s| s.id)
                .eq(PAGE_ORDER.iter().copied())
        );
    }

    #[test]
    fn search_covers_visible_headings_and_new_settings() {
        assert_eq!(results("显示终端时间戳"), [Card::Terminal]);
        assert_eq!(results("缩略图"), [Card::Editor]);
        assert_eq!(results("minimap"), [Card::Editor]);
        assert_eq!(results("代码折叠"), [Card::Editor]);
        assert_eq!(results("缩进参考线"), [Card::Editor]);
        assert_eq!(results("彩色括号"), [Card::Editor]);
        assert_eq!(results("右侧面板"), [Card::Workspace]);
        assert_eq!(results("左侧栏"), [Card::Workspace]);
        assert_eq!(results("天气反馈"), [Card::Weather]);
        assert_eq!(results("选区颜色"), [Card::Selection]);
        assert_eq!(results("日志目录"), [Card::Logs]);
        assert_eq!(results("ft 以独立标签打开"), [Card::Shell]);
        assert_eq!(results("custom"), [Card::TerminalType, Card::EditorType]);
        assert_eq!(results("还原字体"), [Card::TerminalType, Card::EditorType]);
        assert!(results("customs").is_empty());
        assert!(results("保存设置").is_empty());
        assert!(results("远鸟").is_empty());
    }
}
