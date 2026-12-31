//! Optional, zero-allocation path-layer hints for AOSP, MediaTek (MTK), and
//! Rockchip (RK) trees. Disabled by default so veteran engineers see zero noise.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PathHint {
    pub platform: &'static str,
    pub badge: &'static str,
    pub summary: &'static str,
}

impl PathHint {
    pub(crate) fn chip_text(self) -> String {
        format!("{} · {}", self.platform, self.badge)
    }

    pub(crate) fn tooltip_line(self) -> String {
        format!("[{}] {} — {}", self.platform, self.badge, self.summary)
    }
}

struct Rule {
    needle: &'static str,
    hint: PathHint,
}

const fn hint(platform: &'static str, badge: &'static str, summary: &'static str) -> PathHint {
    PathHint {
        platform,
        badge,
        summary,
    }
}

// Ordered from most specific (vendor/SoC/subsystem) to broader AOSP layers.
const SEGMENT_RULES: &[Rule] = &[
    // --- Rockchip (RK) ---
    Rule {
        needle: "hardware/rockchip/audio",
        hint: hint("RK", "音频 HAL", "Rockchip 音频 HAL 实现，对接 TinyALSA/声卡驱动与 frameworks/av"),
    },
    Rule {
        needle: "hardware/rockchip/hwcomposer",
        hint: hint("RK", "显示 HWC", "Rockchip 显示合成器（HWComposer），负责图层送显与 DRM/KMS"),
    },
    Rule {
        needle: "hardware/rockchip/drmhwc2",
        hint: hint("RK", "显示 HWC2", "Rockchip DRM HWComposer 2 实现，对接内核 DRM 显示管线"),
    },
    Rule {
        needle: "hardware/rockchip/camera",
        hint: hint("RK", "相机 HAL", "Rockchip 相机 HAL 与 ISP/V4L2 适配层"),
    },
    Rule {
        needle: "hardware/rockchip/libgralloc",
        hint: hint("RK", "Gralloc", "Rockchip 图形缓冲区分配器（DMA-BUF / Mali GPU）"),
    },
    Rule {
        needle: "hardware/rockchip/libgpu",
        hint: hint("RK", "GPU 适配", "Rockchip GPU 用户态库与集成配置"),
    },
    Rule {
        needle: "hardware/rockchip/power",
        hint: hint("RK", "电源 HAL", "Rockchip 电源与性能调度 HAL"),
    },
    Rule {
        needle: "hardware/rockchip/sensors",
        hint: hint("RK", "传感器 HAL", "Rockchip 传感器 HAL 适配层"),
    },
    Rule {
        needle: "hardware/rockchip",
        hint: hint("RK", "HAL 实现", "Rockchip 平台硬件抽象层实现（通常覆盖或补充 AOSP 通用接口）"),
    },
    Rule {
        needle: "vendor/rockchip",
        hint: hint("RK", "私有层", "Rockchip 私有库、服务、预置应用与固件配置"),
    },
    Rule {
        needle: "device/rockchip",
        hint: hint("RK", "板级配置", "Rockchip 产品/芯片板级配置（init.rc、权限、BoardConfig、分区）"),
    },
    Rule {
        needle: "arch/arm64/boot/dts/rockchip",
        hint: hint("RK", "设备树 DTS", "RK64 位芯片设备树，定义引脚复用、时钟、屏幕、音频、USB 等硬件"),
    },
    Rule {
        needle: "arch/arm/boot/dts/rockchip",
        hint: hint("RK", "设备树 DTS", "RK32 位芯片设备树，描述板级外设与总线连接"),
    },
    Rule {
        needle: "drivers/gpu/drm/rockchip",
        hint: hint("RK", "DRM 驱动", "Rockchip 显示控制器 VOP/MIPI/HDMI/eDP 内核驱动"),
    },
    Rule {
        needle: "sound/soc/rockchip",
        hint: hint("RK", "音频驱动", "Rockchip I2S/PDM/SPDIF 与 Codec 内核声卡驱动"),
    },
    Rule {
        needle: "drivers/media/platform/rockchip",
        hint: hint("RK", "媒体驱动", "Rockchip ISP/CIF/RGA/编解码内核驱动"),
    },
    Rule {
        needle: "external/rk_tee_user",
        hint: hint("RK", "TEE 安全", "Rockchip OP-TEE 用户态安全组件"),
    },
    Rule {
        needle: "external/rknpu",
        hint: hint("RK", "NPU 组件", "Rockchip NPU 运行时/驱动接口"),
    },
    // --- MediaTek (MTK) ---
    Rule {
        needle: "vendor/mediatek/proprietary/hardware/audio",
        hint: hint("MTK", "音频 HAL", "MTK 私有音频 HAL 实现，常覆盖或扩展 AOSP hardware/interfaces/audio"),
    },
    Rule {
        needle: "vendor/mediatek/proprietary/hardware",
        hint: hint("MTK", "硬件 HAL", "MTK 私有硬件抽象层实现（显示/相机/音频/传感器/充电等）"),
    },
    Rule {
        needle: "vendor/mediatek/proprietary/frameworks",
        hint: hint("MTK", "私有框架", "MTK 对 AOSP Framework 的私有扩展与覆盖"),
    },
    Rule {
        needle: "vendor/mediatek/proprietary/packages",
        hint: hint("MTK", "私有应用", "MTK 预置系统应用与工厂/调试工具"),
    },
    Rule {
        needle: "vendor/mediatek/proprietary/external",
        hint: hint("MTK", "外部库", "MTK 私有第三方或芯片相关用户态库"),
    },
    Rule {
        needle: "vendor/mediatek",
        hint: hint("MTK", "私有层", "MediaTek 平台私有代码、库与闭源固件"),
    },
    Rule {
        needle: "device/mediatek",
        hint: hint("MTK", "板级配置", "MTK 芯片公共与项目板级配置（BoardConfig、init、SELinux）"),
    },
    Rule {
        needle: "drivers/misc/mediatek",
        hint: hint("MTK", "内核驱动", "MTK 平台专用内核驱动（电源/充电/显示/LCM/传感器/PMIC 等）"),
    },
    Rule {
        needle: "arch/arm64/boot/dts/mediatek",
        hint: hint("MTK", "设备树 DTS", "MTK 64 位芯片与项目设备树，定义硬件引脚与外设参数"),
    },
    Rule {
        needle: "arch/arm/boot/dts/mediatek",
        hint: hint("MTK", "设备树 DTS", "MTK 32 位芯片与项目设备树"),
    },
    Rule {
        needle: "sound/soc/mediatek",
        hint: hint("MTK", "音频驱动", "MTK 声卡、AFE 与 Codec 内核驱动"),
    },
    // --- Generic Kernel subsystems ---
    Rule {
        needle: "drivers/gpu/drm/panel",
        hint: hint("内核", "屏幕 Panel 驱动", "MIPI/eDP/LVDS 液晶屏驱动，排查花屏/黑屏/背光常用"),
    },
    Rule {
        needle: "drivers/gpu/drm",
        hint: hint("内核", "DRM 显示", "Linux DRM/KMS 显示子系统驱动"),
    },
    Rule {
        needle: "drivers/power/supply",
        hint: hint("内核", "电源/充电", "电池电量、充电 IC 与 USB PD 驱动"),
    },
    Rule {
        needle: "drivers/usb",
        hint: hint("内核", "USB 驱动", "USB 控制器、OTG/Type-C 与外设驱动"),
    },
    Rule {
        needle: "drivers/i2c",
        hint: hint("内核", "I2C 驱动", "I2C 总线与控制器驱动"),
    },
    Rule {
        needle: "drivers/input",
        hint: hint("内核", "输入/触控", "按键、触摸屏等输入设备驱动"),
    },
    Rule {
        needle: "arch/arm64/configs",
        hint: hint("内核", "defconfig", "64 位内核默认编译配置（开关驱动宏）"),
    },
    // --- AOSP standard layers ---
    Rule {
        needle: "frameworks/base/services",
        hint: hint("AOSP", "SystemServer", "系统核心 Java 服务实现，通过 Binder 对外提供能力"),
    },
    Rule {
        needle: "frameworks/base/core/java",
        hint: hint("AOSP", "Framework API", "面向 App 与系统的基础 Java API 与 Manager 客户端"),
    },
    Rule {
        needle: "frameworks/base/packages/systemui",
        hint: hint("AOSP", "SystemUI", "状态栏、导航栏、通知栏、锁屏与快捷开关"),
    },
    Rule {
        needle: "frameworks/base/packages/settingsprovider",
        hint: hint("AOSP", "SettingsProvider", "系统设置数据库（Settings.Global/System/Secure）"),
    },
    Rule {
        needle: "frameworks/base",
        hint: hint("AOSP", "Framework", "Android Java 框架核心（API、资源、SystemServer）"),
    },
    Rule {
        needle: "frameworks/av",
        hint: hint("AOSP", "音视频 AV", "AudioFlinger、MediaServer、Stagefright 等音视频核心服务"),
    },
    Rule {
        needle: "frameworks/native/services/surfaceflinger",
        hint: hint("AOSP", "SurfaceFlinger", "Android 窗口与图层合成核心服务"),
    },
    Rule {
        needle: "frameworks/native/libs/binder",
        hint: hint("AOSP", "Binder", "Android 跨进程通信（IPC）核心库"),
    },
    Rule {
        needle: "frameworks/native",
        hint: hint("AOSP", "Native 框架", "Binder、SurfaceFlinger、Input 等 C++ 原生系统服务"),
    },
    Rule {
        needle: "frameworks/opt",
        hint: hint("AOSP", "可选框架", "Telephony、Net 等可选公共框架模块"),
    },
    Rule {
        needle: "hardware/interfaces/audio",
        hint: hint("AOSP", "Audio HAL 接口", "官方音频 HIDL/AIDL 接口契约（实现通常在 vendor/ 或 hardware/rockchip/）"),
    },
    Rule {
        needle: "hardware/interfaces/graphics",
        hint: hint("AOSP", "Graphics HAL", "官方图形/显示 Composer 与 Allocator 接口定义"),
    },
    Rule {
        needle: "hardware/interfaces/power",
        hint: hint("AOSP", "Power HAL 接口", "官方电源控制 HIDL/AIDL 接口定义"),
    },
    Rule {
        needle: "hardware/interfaces",
        hint: hint("AOSP", "HAL 接口", "AOSP 标准 HIDL/AIDL 硬件接口契约，厂商实现多在 vendor/ 下"),
    },
    Rule {
        needle: "hardware/libhardware",
        hint: hint("AOSP", "旧版 HAL", "传统 C 语言 hw_module_t HAL 头文件与加载框架"),
    },
    Rule {
        needle: "system/core/init",
        hint: hint("AOSP", "init 启动", "Android 第一号用户态进程与 .rc 脚本解析"),
    },
    Rule {
        needle: "system/sepolicy",
        hint: hint("AOSP", "SELinux 策略", "系统 SELinux 安全域与 avc 权限规则"),
    },
    Rule {
        needle: "system/vold",
        hint: hint("AOSP", "存储 Vold", "U 盘、SD 卡与分区挂载守护进程"),
    },
    Rule {
        needle: "system/netd",
        hint: hint("AOSP", "网络 netd", "路由、防火墙与 DNS 网络守护进程"),
    },
    Rule {
        needle: "system/core",
        hint: hint("AOSP", "系统核心", "init、logd、adb、toolbox 等基础原生组件"),
    },
    Rule {
        needle: "packages/apps/settings",
        hint: hint("AOSP", "系统设置", "Android 原生“设置”应用源码"),
    },
    Rule {
        needle: "packages/apps",
        hint: hint("AOSP", "系统应用", "AOSP 预置系统 App（Settings、Launcher、Gallery 等）"),
    },
    Rule {
        needle: "packages/modules",
        hint: hint("AOSP", "Mainline 模块", "APEX/可更新系统模块（蓝牙、Wi-Fi、媒体等）"),
    },
    Rule {
        needle: "packages/services",
        hint: hint("AOSP", "系统服务包", "Telephony、Car、Mms 等后台服务包"),
    },
];

// Single-segment names that are already distinctive across Android/RK/MTK trees.
const DISTINCTIVE_DIRS: &[Rule] = &[
    Rule {
        needle: "out_sys",
        hint: hint("产物", "系统编译输出", "Soong/Make 系统侧构建产物（通常不要手改源码）"),
    },
    Rule {
        needle: "out_hal",
        hint: hint("产物", "HAL 编译输出", "Vendor/HAL 侧构建产物与 compdb 目录"),
    },
    Rule {
        needle: "out_krn",
        hint: hint("产物", "内核编译输出", "Kernel 构建产物与中间文件"),
    },
    Rule {
        needle: "rockdev",
        hint: hint("RK", "镜像产物", "Rockchip 打包生成的 update.img 等烧录镜像目录"),
    },
    Rule {
        needle: "rkbin",
        hint: hint("RK", "固件/Loader", "Rockchip DDR/ATF/MiniLoader 预编译固件"),
    },
    Rule {
        needle: "rkdocs",
        hint: hint("RK", "官方文档", "Rockchip SDK 开发指南、硬件资料与 FAQ"),
    },
    Rule {
        needle: "libnativehelper",
        hint: hint("AOSP", "JNI 辅助库", "Java 与 C/C++ JNI 互操作底层辅助库"),
    },
    Rule {
        needle: "bionic",
        hint: hint("AOSP", "C 库 Bionic", "Android 自研 libc/libm/linker 实现"),
    },
    Rule {
        needle: "dalvik",
        hint: hint("AOSP", "虚拟机相关", "历史遗留虚拟机工具与兼容目录"),
    },
    Rule {
        needle: "u-boot",
        hint: hint("引导", "U-Boot", "Bootloader 引导程序（logo、早期硬件初始化、启动内核）"),
    },
];

// Generic single-segment names only match when the path has an Android/RK/MTK anchor.
const ANCHORED_DIRS: &[Rule] = &[
    Rule {
        needle: "out",
        hint: hint("产物", "编译输出", "构建产物与中间生成文件（请勿直接修改其中源码）"),
    },
    Rule {
        needle: "frameworks",
        hint: hint("AOSP", "框架层", "Android 核心 Java/Native 框架（API、服务、音视频、图形）"),
    },
    Rule {
        needle: "hardware",
        hint: hint("AOSP", "硬件抽象层", "HAL 接口定义与各芯片厂商硬件适配代码"),
    },
    Rule {
        needle: "vendor",
        hint: hint("厂商", "私有/定制层", "芯片厂与客户私有库、服务、覆盖文件（常见 MTK/RK 实现）"),
    },
    Rule {
        needle: "device",
        hint: hint("板级", "产品配置", "具体机型与芯片的 BoardConfig、init 脚本、overlay 与分区定义"),
    },
    Rule {
        needle: "packages",
        hint: hint("AOSP", "应用与模块", "系统应用、Mainline 模块与后台服务包"),
    },
    Rule {
        needle: "system",
        hint: hint("AOSP", "系统核心", "init、SELinux、存储、网络等底层用户态组件"),
    },
    Rule {
        needle: "art",
        hint: hint("AOSP", "ART 运行时", "Android 应用运行时与 AOT/JIT 虚拟机"),
    },
    Rule {
        needle: "libcore",
        hint: hint("AOSP", "核心类库", "java.* / javax.* 基础标准库实现"),
    },
    Rule {
        needle: "bootable",
        hint: hint("AOSP", "引导与恢复", "Recovery 与 bootloader 相关源码"),
    },
    Rule {
        needle: "build",
        hint: hint("AOSP", "构建系统", "Soong/Make 构建脚本与 envsetup.sh"),
    },
    Rule {
        needle: "prebuilts",
        hint: hint("AOSP", "预编译工具", "官方工具链（clang、jdk、python 等），可直接复用"),
    },
    Rule {
        needle: "external",
        hint: hint("AOSP", "第三方开源", "引入的外部 C/C++/Java 开源库"),
    },
];

fn contains_segments(lower_path: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = lower_path[start..].find(needle) {
        let abs = start + pos;
        let end = abs + needle.len();
        let left_ok = abs == 0 || lower_path.as_bytes()[abs - 1] == b'/';
        let right_ok = end == lower_path.len() || lower_path.as_bytes()[end] == b'/';
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn has_android_anchor(lower_path: &str) -> bool {
    [
        "alps",
        "android",
        "aosp",
        "rockchip",
        "rk356",
        "rk357",
        "rk358",
        "rk339",
        "rk332",
        "mediatek",
        "mtk",
        "frameworks/",
        "hardware/interfaces",
        "hardware/rockchip",
        "vendor/mediatek",
        "vendor/rockchip",
        "device/rockchip",
        "device/mediatek",
        "kernel-4.",
        "kernel-5.",
        "kernel-6.",
        "out_sys",
        "out_hal",
        "out_krn",
        "rockdev",
    ]
    .iter()
    .any(|m| lower_path.contains(m))
}

fn kernel_dir_hint(lower_path: &str) -> Option<PathHint> {
    for seg in lower_path.split('/') {
        if let Some(ver) = seg.strip_prefix("kernel-")
            && ver.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            return Some(if lower_path.contains("rockchip") || lower_path.contains("rk35") || lower_path.contains("rk33") {
                hint("RK", "Linux 内核", "Rockchip 平台 Linux 内核源码（驱动、DTS、defconfig）")
            } else if lower_path.contains("mediatek") || lower_path.contains("alps") || lower_path.contains("mtk") {
                hint("MTK", "Linux 内核", "MTK 平台 Linux 内核源码（驱动、DTS、defconfig）")
            } else {
                hint("内核", "Linux 内核", "Android Linux 内核源码（驱动、DTS、defconfig）")
            });
        }
    }
    None
}

pub(crate) fn describe_path(raw: &str) -> Option<PathHint> {
    if raw.is_empty() {
        return None;
    }
    let mut lower = raw.replace('\\', "/");
    while lower.ends_with('/') && lower.len() > 1 {
        lower.pop();
    }
    lower.make_ascii_lowercase();
    for rule in SEGMENT_RULES {
        if contains_segments(&lower, rule.needle) {
            return Some(rule.hint);
        }
    }
    for rule in DISTINCTIVE_DIRS {
        if contains_segments(&lower, rule.needle) {
            return Some(rule.hint);
        }
    }
    if has_android_anchor(&lower) {
        if let Some(k) = kernel_dir_hint(&lower) {
            return Some(k);
        }
        for rule in ANCHORED_DIRS {
            if contains_segments(&lower, rule.needle) {
                return Some(rule.hint);
            }
        }
    }
    None
}

pub(crate) fn append_hint(base: String, path: &str, enabled: bool) -> String {
    if !enabled {
        return base;
    }
    match describe_path(path) {
        Some(h) => format!("{base}\n{}", h.tooltip_line()),
        None => base,
    }
}

/// Safe grep prefix that skips build outputs, VCS metadata, and prebuilts
/// so searches never stall on or dump giant files like `out/.module_paths/files.db`.
pub(crate) const SAFE_GREP_TEMPLATE: &str =
    "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ResourceEntry {
    pub id: &'static str,
    pub category: &'static str,
    pub title: &'static str,
    pub keywords: &'static [&'static str],
    pub mtk_paths: &'static [&'static str],
    pub rk_paths: &'static [&'static str],
    pub aosp_paths: &'static [&'static str],
    pub config_keys: &'static [&'static str],
    pub search_hint: &'static str,
    pub notes: &'static str,
}

pub(crate) const RESOURCE_ENTRIES: &[ResourceEntry] = &[
    // --- 启动与显示 ---
    ResourceEntry {
        id: "lk_logo",
        category: "启动与显示",
        title: "LK 开机 Logo / 壁纸",
        keywords: &[
            "壁纸", "logo", "uboot", "lk", "开机", "开机图", "开机画面", "boot_logo",
            "bootlogo", "bmp", "wsvganll", "fhdplus", "mtk", "rk",
        ],
        mtk_paths: &[
            "vendor/mediatek/proprietary/bootable/bootloader/lk/dev/logo/",
            "vendor/mediatek/proprietary/bootable/bootloader/lk/dev/logo/<name>/<name>_uboot.bmp",
            "vendor/mediatek/proprietary/bootable/bootloader/lk/dev/logo/<name>/<name>_kernel.bmp",
        ],
        rk_paths: &["u-boot/logo.bmp", "kernel/logo.bmp", "kernel/logo_kernel.bmp"],
        aosp_paths: &["bootable/bootloader/"],
        config_keys: &["BOOT_LOGO", "MTK_LCM_PHYSICAL_ROTATION", "LOGO_BMP"],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"BOOT_LOGO\" device/ vendor/mediatek/proprietary/bootable/bootloader/lk/project/",
        notes: "MTK 常用 24 位 BMP（uboot 与 kernel 两张图），方向与 MTK_LCM_PHYSICAL_ROTATION（如 90/270）联动；RK 直接替换 u-boot 与 kernel 下的 logo.bmp。",
    },
    ResourceEntry {
        id: "bootanimation",
        category: "启动与显示",
        title: "Android 开机动画",
        keywords: &[
            "开机动画", "动画", "bootanimation", "bootanimation.zip", "开机", "desc.txt",
            "media", "aosp",
        ],
        mtk_paths: &["vendor/mediatek/proprietary/custom/", "device/mediatek/"],
        rk_paths: &["device/rockchip/common/", "vendor/rockchip/common/"],
        aosp_paths: &[
            "product/media/bootanimation.zip",
            "system/media/bootanimation.zip",
            "vendor/media/bootanimation.zip",
            "frameworks/base/cmds/bootanimation/",
        ],
        config_keys: &[
            "PRODUCT_COPY_FILES",
            "ro.boot.quiescent",
            "debug.sf.nobootanimation",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"bootanimation.zip\" device/ vendor/",
        notes: "bootanimation.zip 必须以零压缩 Store（zip -0）打包，desc.txt 末行保留换行且格式为 宽 高 帧率；注意 PRODUCT_COPY_FILES 覆盖优先级。",
    },
    ResourceEntry {
        id: "lk_lcm",
        category: "启动与显示",
        title: "LK / U-Boot 屏驱 (LCM / Panel)",
        keywords: &[
            "lcm", "panel", "屏驱", "屏幕", "显示", "lk", "uboot", "bootloader", "mipi",
            "dsi", "黑屏", "花屏", "mtk", "rk",
        ],
        mtk_paths: &[
            "vendor/mediatek/proprietary/bootable/bootloader/lk/dev/lcm/",
            "vendor/mediatek/proprietary/bootable/bootloader/lk2/platform/mediatek/common/disp/",
        ],
        rk_paths: &[
            "u-boot/drivers/video/drm/",
            "u-boot/drivers/video/drm/rockchip_display.c",
        ],
        aosp_paths: &["bootable/bootloader/"],
        config_keys: &["CUSTOM_LK_LCM", "CONFIG_DRM_ROCKCHIP", "CONFIG_DM_VIDEO"],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"CUSTOM_LK_LCM\" vendor/mediatek/ device/mediatek/",
        notes: "点屏先保证 Bootloader Logo 正常；MTK 同步维护 mt65xx_lcm_list.c 与项目 .mk 的 CUSTOM_LK_LCM，RK 主要在 u-boot DTS 启用 panel 节点。",
    },
    ResourceEntry {
        id: "kernel_panel",
        category: "启动与显示",
        title: "Kernel 屏驱 / DRM / Panel",
        keywords: &[
            "panel", "drm", "lcm", "mipi", "edp", "lvds", "屏驱", "屏幕", "显示", "花屏",
            "闪屏", "黑屏", "vop", "dsi", "mtk", "rk",
        ],
        mtk_paths: &[
            "kernel*/drivers/misc/mediatek/lcm/",
            "kernel*/drivers/gpu/drm/panel/",
            "kernel*/drivers/gpu/drm/mediatek/",
        ],
        rk_paths: &["kernel/drivers/gpu/drm/panel/", "kernel/drivers/gpu/drm/rockchip/"],
        aosp_paths: &["drivers/gpu/drm/panel/", "drivers/gpu/drm/"],
        config_keys: &[
            "CUSTOM_KERNEL_LCM",
            "CONFIG_DRM_PANEL_SIMPLE",
            "CONFIG_DRM_MEDIATEK",
            "CONFIG_DRM_ROCKCHIP",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"panel-init-sequence\" kernel*/arch/arm64/boot/dts/",
        notes: "Linux 5.x/6.x 新平台普遍迁移到 DRM panel 框架；RK 可在 DTS 通过 panel-init-sequence 调试初始化序列，MTK 旧平台多用 drivers/misc/mediatek/lcm/。",
    },
    ResourceEntry {
        id: "hwc_surfaceflinger",
        category: "启动与显示",
        title: "显示合成 HWC / SurfaceFlinger",
        keywords: &[
            "hwc", "hwcomposer", "surfaceflinger", "sf", "显示合成", "图层", "显示",
            "composer", "gralloc", "vop", "mtk", "rk", "aosp",
        ],
        mtk_paths: &[
            "hardware/mediatek/hwc*",
            "vendor/mediatek/proprietary/hardware/hwcomposer/",
        ],
        rk_paths: &[
            "hardware/rockchip/hwcomposer/",
            "hardware/rockchip/drmhwc2/",
            "hardware/rockchip/libgralloc/",
        ],
        aosp_paths: &[
            "frameworks/native/services/surfaceflinger/",
            "hardware/interfaces/graphics/composer/",
        ],
        config_keys: &[
            "ro.surface_flinger.primary_display_orientation",
            "debug.sf.hwc",
            "TARGET_USES_HWC2",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"primary_display_orientation\" device/ vendor/",
        notes: "排查卡顿、撕裂、旋转异常先看 dumpsys SurfaceFlinger；RK 多使用 hwcomposer/drmhwc2 对接 DRM/KMS，MTK 常见 hwc2/hwc3 与显示管线协作。",
    },
    ResourceEntry {
        id: "backlight",
        category: "启动与显示",
        title: "背光 Backlight",
        keywords: &[
            "backlight", "bl", "pwm", "brightness", "leds", "背光", "亮度", "pwm_bl",
            "leds-mtk", "mtk", "rk",
        ],
        mtk_paths: &[
            "kernel*/drivers/misc/mediatek/leds/",
            "vendor/mediatek/proprietary/hardware/lights/",
        ],
        rk_paths: &[
            "kernel/drivers/video/backlight/pwm_bl.c",
            "kernel/drivers/video/backlight/",
        ],
        aosp_paths: &["drivers/video/backlight/", "hardware/interfaces/light/"],
        config_keys: &[
            "CONFIG_BACKLIGHT_PWM",
            "CONFIG_LEDS_MTK_DISP",
            "config_screenBrightnessSettingDefault",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"pwm-backlight\\|brightness-levels\" kernel*/arch/arm64/boot/dts/",
        notes: "亮度曲线异常或息屏漏光检查 DTS brightness-levels/enable-gpios；调试节点位于 /sys/class/backlight/。",
    },
    ResourceEntry {
        id: "hdmi_dp",
        category: "启动与显示",
        title: "HDMI / DP / 视频输出",
        keywords: &[
            "hdmi", "dp", "displayport", "edid", "hdcp", "视频输出", "投屏", "外接屏",
            "mtk", "rk",
        ],
        mtk_paths: &[
            "kernel*/drivers/misc/mediatek/hdmi/",
            "vendor/mediatek/proprietary/hardware/hdmi/",
        ],
        rk_paths: &[
            "kernel/drivers/gpu/drm/rockchip/dw_hdmi-rockchip.c",
            "kernel/drivers/gpu/drm/bridge/synopsys/",
        ],
        aosp_paths: &[
            "drivers/gpu/drm/bridge/",
            "frameworks/base/services/core/java/com/android/server/hdmi/",
        ],
        config_keys: &[
            "CONFIG_DRM_DW_HDMI",
            "CONFIG_MTK_HDMI_SUPPORT",
            "persist.sys.resolution.aux",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"dw_hdmi\\|hdcp\" kernel*/arch/arm64/boot/dts/ kernel*/drivers/gpu/drm/",
        notes: "无输出或分辨率不对先读 /sys/class/drm/ 下的 modes 与 edid，核对 HPD 热插拔检测与 HDMI 音频通道绑定。",
    },
    // --- 驱动与外设 ---
    ResourceEntry {
        id: "dts",
        category: "驱动与外设",
        title: "设备树 DTS / DTSI",
        keywords: &[
            "dts", "dtsi", "dtbo", "设备树", "devicetree", "pinmux", "pinctrl", "i2c",
            "gpio", "clock", "mtk", "rk",
        ],
        mtk_paths: &[
            "kernel*/arch/arm64/boot/dts/mediatek/",
            "kernel*/arch/arm/boot/dts/mediatek/",
        ],
        rk_paths: &[
            "kernel/arch/arm64/boot/dts/rockchip/",
            "kernel/arch/arm/boot/dts/rockchip/",
        ],
        aosp_paths: &["arch/arm64/boot/dts/"],
        config_keys: &["TARGET_KERNEL_DTS", "DTC_FLAGS", "PRODUCT_DTBO_IMAGE"],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"compatible =\" kernel*/arch/arm64/boot/dts/",
        notes: "引脚复用、I2C 地址、中断、供电 regulator 和屏幕时序首选查 DTS；注意公共 .dtsi 与机型主 .dts 的覆盖顺序及 dtbo.img。",
    },
    ResourceEntry {
        id: "defconfig",
        category: "驱动与外设",
        title: "Kernel Defconfig",
        keywords: &[
            "defconfig", "kconfig", "config", "内核配置", "宏", "menuconfig", "驱动开关",
            "rockchip_defconfig", "mtk", "rk",
        ],
        mtk_paths: &["kernel*/arch/arm64/configs/", "kernel*/arch/arm/configs/"],
        rk_paths: &[
            "kernel/arch/arm64/configs/rockchip_defconfig",
            "kernel/arch/arm64/configs/",
        ],
        aosp_paths: &["arch/arm64/configs/gki_defconfig"],
        config_keys: &["KERNEL_DEFCONFIG", "TARGET_KERNEL_CONFIG", "CONFIG_"],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"CONFIG_TOUCHSCREEN\" kernel*/arch/arm64/configs/",
        notes: "先确认实际生效的 *_defconfig（以及 debug_defconfig 或 fragment）；新增驱动宏需确认 Kconfig 依赖避免被自动裁剪。",
    },
    ResourceEntry {
        id: "touchscreen",
        category: "驱动与外设",
        title: "触摸屏 TP",
        keywords: &[
            "tp", "touch", "touchscreen", "触摸", "触摸屏", "触控", "gt9xx", "goodix",
            "focaltech", "ft5x", "ilitek", "idc", "mtk", "rk",
        ],
        mtk_paths: &[
            "kernel*/drivers/input/touchscreen/mediatek/",
            "kernel*/drivers/input/touchscreen/",
        ],
        rk_paths: &["kernel/drivers/input/touchscreen/"],
        aosp_paths: &[
            "drivers/input/touchscreen/",
            "frameworks/native/services/inputflinger/",
        ],
        config_keys: &[
            "CONFIG_TOUCHSCREEN_MTK",
            "CONFIG_TOUCHSCREEN_GOODIX",
            "CONFIG_TOUCHSCREEN_FTS",
            "tpd_resolution",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"touchscreen\" kernel*/arch/arm64/boot/dts/ kernel*/drivers/input/touchscreen/",
        notes: "无触控或坐标反向先用 getevent -lt 看原始上报，再核对 I2C probe、reset/int GPIO、固件以及 swap-x-y/flip。",
    },
    ResourceEntry {
        id: "keys_gpio_hall",
        category: "驱动与外设",
        title: "按键 / GPIO / 霍尔",
        keywords: &[
            "key", "button", "gpio", "hall", "kpd", "pwrkey", "rk805-pwrkey", "按键",
            "音量键", "电源键", "霍尔", "皮套", "input", "kl", "mtk", "rk",
        ],
        mtk_paths: &[
            "kernel*/drivers/input/keyboard/mediatek/",
            "kernel*/drivers/misc/mediatek/kpd/",
        ],
        rk_paths: &[
            "kernel/drivers/input/keyboard/",
            "kernel/drivers/input/misc/rk805-pwrkey.c",
        ],
        aosp_paths: &[
            "drivers/input/keyboard/",
            "system/usr/keylayout/",
            "frameworks/base/services/core/java/com/android/server/policy/PhoneWindowManager.java",
        ],
        config_keys: &[
            "CONFIG_KEYBOARD_MTK",
            "CONFIG_INPUT_RK805_PWRKEY",
            "CONFIG_KEYBOARD_GPIO",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"rk805-pwrkey\\|gpio-keys\\|kpd\" kernel*/arch/arm64/boot/dts/",
        notes: "按键链路：内核 KEY_* → .kl 映射表 → KeyEvent → PhoneWindowManager；霍尔开关常用 gpio-keys 上报 SW_LID。",
    },
    ResourceEntry {
        id: "sensor",
        category: "驱动与外设",
        title: "传感器 Sensor",
        keywords: &[
            "sensor", "gsensor", "gyro", "accel", "als", "ps", "iio", "传感器", "重力",
            "陀螺仪", "光感", "距感", "磁力计", "mtk", "rk",
        ],
        mtk_paths: &[
            "kernel*/drivers/misc/mediatek/sensors-1.0/",
            "vendor/mediatek/proprietary/hardware/sensor/",
        ],
        rk_paths: &[
            "kernel/drivers/input/sensors/",
            "kernel/drivers/iio/",
            "hardware/rockchip/sensors/",
        ],
        aosp_paths: &["drivers/iio/", "hardware/interfaces/sensors/"],
        config_keys: &[
            "CONFIG_CUSTOM_KERNEL_ACCELEROMETER",
            "BOARD_GRAVITY_SENSOR_SUPPORT",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"sensors-1.0\\|orientation\" kernel*/drivers/ device/",
        notes: "重力方向不对优先修正驱动方向矩阵（orientation/direction），不要硬改上层；运行时用 dumpsys sensorservice 验证。",
    },
    ResourceEntry {
        id: "usb_typec",
        category: "驱动与外设",
        title: "USB / Type-C / OTG / ADB",
        keywords: &[
            "usb", "typec", "type-c", "otg", "adb", "mtp", "dwc3", "gadget", "usb20",
            "phy", "pd", "mtk", "rk", "aosp",
        ],
        mtk_paths: &[
            "kernel*/drivers/misc/mediatek/usb20/",
            "kernel*/drivers/misc/mediatek/typec/",
        ],
        rk_paths: &["kernel/drivers/usb/dwc3/", "kernel/drivers/phy/rockchip/"],
        aosp_paths: &[
            "drivers/usb/dwc3/",
            "system/core/init/init.usb.rc",
            "system/core/rootdir/init.usb.configfs.rc",
        ],
        config_keys: &[
            "sys.usb.config",
            "persist.sys.usb.config",
            "CONFIG_USB_DWC3",
            "CONFIG_TYPEC",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"dr_mode\\|init.usb\" kernel*/arch/arm64/boot/dts/ system/core/rootdir/ device/",
        notes: "OTG/Host 切换异常检查 DTS dr_mode（host/peripheral/otg）、VBUS 供电及 extcon/Type-C CC 芯片配置。",
    },
    // --- 音频与多媒体 ---
    ResourceEntry {
        id: "audio_hal",
        category: "音频与多媒体",
        title: "音频 HAL",
        keywords: &[
            "audio", "音频", "声音", "hal", "tinyalsa", "speaker", "喇叭", "mic",
            "麦克风", "mtk", "rk", "aosp",
        ],
        mtk_paths: &["vendor/mediatek/proprietary/hardware/audio/"],
        rk_paths: &["hardware/rockchip/audio/"],
        aosp_paths: &[
            "hardware/libhardware/modules/audio/",
            "hardware/interfaces/audio/",
            "frameworks/av/services/audioflinger/",
        ],
        config_keys: &[
            "USE_LEGACY_AUDIO_POLICY",
            "BOARD_USES_ALSA_AUDIO",
            "TARGET_USES_TINYALSA",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"audio_hw_device\" hardware/ vendor/mediatek/proprietary/hardware/audio/",
        notes: "无声或破音先用 tinyplay/tinycap/tinymix 绕过 Android 验证声卡通路，再排查 AudioFlinger 与厂商音频 HAL 路由。",
    },
    ResourceEntry {
        id: "audio_policy",
        category: "音频与多媒体",
        title: "音频策略配置 Audio Policy",
        keywords: &[
            "audio", "音频", "policy", "mixer", "effects", "audio_policy",
            "mixer_paths", "audio_effects", "xml", "路由", "音量", "mtk", "rk", "aosp",
        ],
        mtk_paths: &[
            "device/mediatek/",
            "vendor/mediatek/proprietary/hardware/audio/common/",
        ],
        rk_paths: &[
            "device/rockchip/common/audio/",
            "hardware/rockchip/audio/tinyalsa_hal/",
        ],
        aosp_paths: &[
            "frameworks/av/services/audiopolicy/config/",
            "hardware/interfaces/audio/",
        ],
        config_keys: &[
            "audio_policy_configuration.xml",
            "mixer_paths.xml",
            "audio_effects.xml",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"audio_policy_configuration.xml\" device/ vendor/",
        notes: "输出端口、采样率与路由拓扑在 audio_policy_configuration.xml；注意确认 vendor/etc/ 与 odm/etc/ 下实际生效的副本。",
    },
    ResourceEntry {
        id: "audio_codec",
        category: "音频与多媒体",
        title: "音频 Codec / ASoC 内核驱动",
        keywords: &[
            "audio", "音频", "codec", "asoc", "alsa", "i2s", "pdm", "spdif", "afe",
            "声卡", "es8316", "es8388", "rt5640", "mtk", "rk",
        ],
        mtk_paths: &["kernel*/sound/soc/mediatek/"],
        rk_paths: &["kernel/sound/soc/rockchip/"],
        aosp_paths: &["sound/soc/codecs/", "sound/soc/"],
        config_keys: &[
            "CONFIG_SND_SOC_ROCKCHIP",
            "CONFIG_SND_SOC_MTK",
            "CONFIG_SND_SOC_ES8316",
            "CONFIG_SND_SOC_ES8388",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"simple-audio-card\" kernel*/arch/arm64/boot/dts/",
        notes: "声卡未注册先看 /proc/asound/cards 与 dmesg 中 asoc/i2s 日志；常见原因是 MCLK、I2C 地址或 Codec 供电未开。",
    },
    ResourceEntry {
        id: "camera_sensor",
        category: "音频与多媒体",
        title: "Camera 传感器驱动 (Kernel)",
        keywords: &[
            "camera", "cam", "sensor", "imgsensor", "相机", "摄像头", "v4l2", "i2c",
            "csi", "ov", "imx", "gc", "mtk", "rk",
        ],
        mtk_paths: &["kernel*/drivers/misc/mediatek/imgsensor/"],
        rk_paths: &[
            "kernel/drivers/media/i2c/",
            "kernel/drivers/media/platform/rockchip/",
        ],
        aosp_paths: &["drivers/media/i2c/", "drivers/media/v4l2-core/"],
        config_keys: &[
            "CUSTOM_KERNEL_IMGSENSOR",
            "CONFIG_VIDEO_ROCKCHIP_ISP",
            "CONFIG_VIDEO_ROCKCHIP_CIF",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"CUSTOM_KERNEL_IMGSENSOR\" device/mediatek/ kernel*/",
        notes: "模组点亮重点查 AVDD/DVDD/IOVDD 上电时序、MCLK、reset/pwdn 与 I2C sensor ID；RK 可用 media-ctl -p 看拓扑。",
    },
    ResourceEntry {
        id: "camera_hal",
        category: "音频与多媒体",
        title: "Camera HAL / Tuning / IQ",
        keywords: &[
            "camera", "cam", "hal", "mtkcam", "rkaiq", "iq", "tuning", "isp", "3a",
            "awb", "ae", "af", "相机", "效果", "mtk", "rk",
        ],
        mtk_paths: &[
            "vendor/mediatek/proprietary/hardware/mtkcam*",
            "vendor/mediatek/proprietary/custom/",
        ],
        rk_paths: &["external/camera_engine_rkaiq/", "hardware/rockchip/camera/"],
        aosp_paths: &["hardware/interfaces/camera/", "frameworks/av/services/camera/"],
        config_keys: &[
            "MTK_CAM_BGSERVICE_SUPPORT",
            "BOARD_CAMERA_SUPPORT_RKAIQ",
            "BOARD_CAMERA_SUPPORT",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"rkaiq\\|mtkcam\" device/ vendor/ external/",
        notes: "偏色、过曝、噪点属于 ISP/IQ 调优层；RK IQ 参数在 rkaiq，MTK 调参数据一般在 proprietary/custom/.../hal/imgsensor/。",
    },
    // --- 连接与射频 ---
    ResourceEntry {
        id: "wifi",
        category: "连接与射频",
        title: "Wi-Fi 驱动与固件",
        keywords: &[
            "wifi", "wlan", "wireless", "无线", "网络", "固件", "firmware", "sdio",
            "pcie", "ap6256", "rtl", "aic", "mtk", "rk",
        ],
        mtk_paths: &[
            "kernel*/drivers/misc/mediatek/connectivity/",
            "vendor/mediatek/proprietary/hardware/connectivity/wlan/",
        ],
        rk_paths: &[
            "kernel/drivers/net/wireless/rockchip_wlan/",
            "external/wifi_driver/",
            "vendor/firmware/",
        ],
        aosp_paths: &["packages/modules/Wifi/", "hardware/interfaces/wifi/"],
        config_keys: &[
            "BOARD_WLAN_DEVICE",
            "WIFI_DRIVER_FW_PATH_STA",
            "MTK_WLAN_SUPPORT",
            "CONFIG_BCMDHD",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"BOARD_WLAN_DEVICE\\|WIFI_DRIVER_FW_PATH\" device/ vendor/",
        notes: "Wi-Fi 打不开多因 .ko 未加载、SDIO 供电异常或 vendor/etc/firmware/ 缺固件；RK 常用 bcmdhd/rkwifi 自动探测。",
    },
    ResourceEntry {
        id: "bluetooth",
        category: "连接与射频",
        title: "Bluetooth 蓝牙",
        keywords: &[
            "bt", "bluetooth", "ble", "a2dp", "sco", "uart", "蓝牙", "libbt",
            "rfkill", "mtk", "rk", "aosp",
        ],
        mtk_paths: &[
            "kernel*/drivers/misc/mediatek/connectivity/bt/",
            "vendor/mediatek/proprietary/hardware/connectivity/bt/",
        ],
        rk_paths: &["hardware/rockchip/libbt/", "vendor/rockchip/common/"],
        aosp_paths: &["packages/modules/Bluetooth/", "hardware/interfaces/bluetooth/"],
        config_keys: &[
            "BOARD_HAVE_BLUETOOTH",
            "BOARD_BLUETOOTH_BDROID_BUILDCFG_INCLUDE_DIR",
            "MTK_BT_SUPPORT",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"BOARD_HAVE_BLUETOOTH\\|libbt\" device/ hardware/rockchip/",
        notes: "蓝牙启动失败重点核对 UART 设备节点、波特率、BT_REG_ON/WAKE 引脚和固件文件名；抓包可开 HCI snoop 日志。",
    },
    ResourceEntry {
        id: "gnss_gps",
        category: "连接与射频",
        title: "GPS / GNSS",
        keywords: &[
            "gps", "gnss", "location", "定位", "导航", "北斗", "connectivity", "mtk",
            "aosp",
        ],
        mtk_paths: &[
            "kernel*/drivers/misc/mediatek/connectivity/gps/",
            "vendor/mediatek/proprietary/hardware/connectivity/gps/",
        ],
        rk_paths: &["device/rockchip/common/"],
        aosp_paths: &[
            "hardware/interfaces/gnss/",
            "frameworks/base/services/core/java/com/android/server/location/",
        ],
        config_keys: &["MTK_GPS_SUPPORT", "BOARD_HAS_GPS", "ro.hardware.gps"],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"MTK_GPS_SUPPORT\\|hardware/interfaces/gnss\" device/ vendor/",
        notes: "外场定位验证关注 NMEA 输出、AGPS/EPO 配置及 GNSS HAL 服务是否正常注册。",
    },
    ResourceEntry {
        id: "modem_ril",
        category: "连接与射频",
        title: "Modem / RIL / 基带",
        keywords: &[
            "modem", "ril", "baseband", "telephony", "sim", "lte", "4g", "5g", "基带",
            "蜂窝", "通信", "短信", "电话", "mtk", "aosp",
        ],
        mtk_paths: &[
            "vendor/mediatek/proprietary/hardware/ril/",
            "vendor/mediatek/proprietary/modem/",
        ],
        rk_paths: &["vendor/rockchip/common/rild/"],
        aosp_paths: &[
            "packages/services/Telephony/",
            "hardware/interfaces/radio/",
            "frameworks/opt/telephony/",
        ],
        config_keys: &["MTK_TELEPHONY_MODE", "rild.libpath", "ro.radio.noril"],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"rild.libpath\\|MTK_TELEPHONY_MODE\" device/ vendor/",
        notes: "纯 Wi-Fi 机型设 ro.radio.noril=yes 关闭 RIL；无信号先查 logcat -b radio 与 SIM 卡槽、Modem 固件匹配。",
    },
    // --- 电源与充电 ---
    ResourceEntry {
        id: "charger_battery",
        category: "电源与充电",
        title: "充电 / 电池 / FuelGauge",
        keywords: &[
            "charger", "battery", "fuelgauge", "fg", "bat", "充电", "电池", "电量",
            "快充", "pe", "pd", "rk817", "mtk", "rk",
        ],
        mtk_paths: &[
            "kernel*/drivers/power/supply/mediatek/",
            "kernel*/drivers/misc/mediatek/power/",
        ],
        rk_paths: &[
            "kernel/drivers/power/supply/rk817_charger.c",
            "kernel/drivers/power/supply/rk817_battery.c",
        ],
        aosp_paths: &[
            "drivers/power/supply/",
            "system/core/healthd/",
            "hardware/interfaces/health/",
        ],
        config_keys: &[
            "MTK_CHARGER_NEW_ARCH",
            "CONFIG_CHARGER_RK817",
            "CONFIG_BATTERY_RK817",
            "MTK_FUEL_GAUGE",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"MTK_CHARGER_NEW_ARCH\\|rk817_charger\\|bat_curve\" kernel*/ device/",
        notes: "电量跳变或充不满核对电池曲线（ZCV/battery_table）、采样电阻与 NTC 温度表；状态在 /sys/class/power_supply/。",
    },
    ResourceEntry {
        id: "pmic_regulator",
        category: "电源与充电",
        title: "PMIC / Regulator / 电源管理",
        keywords: &[
            "pmic", "regulator", "ldo", "dcdc", "vdd", "rk808", "rk809", "rk817",
            "mt63", "电源", "供电", "关机", "休眠", "mtk", "rk",
        ],
        mtk_paths: &["kernel*/drivers/mfd/mt63*.c", "kernel*/drivers/regulator/mt63*"],
        rk_paths: &[
            "kernel/drivers/mfd/rk808.c",
            "kernel/drivers/regulator/rk808-regulator.c",
        ],
        aosp_paths: &["drivers/mfd/", "drivers/regulator/"],
        config_keys: &[
            "CONFIG_MFD_RK808",
            "CONFIG_REGULATOR_RK808",
            "CONFIG_MFD_MT6397",
            "CONFIG_MFD_MT6358",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"regulator-min-microvolt\" kernel*/arch/arm64/boot/dts/",
        notes: "修改 LDO/DCDC 电压务必核对原理图与器件手册；休眠漏电排查重点看 /sys/kernel/debug/regulator/regulator_summary。",
    },
    ResourceEntry {
        id: "thermal",
        category: "电源与充电",
        title: "温控 Thermal / 性能调频",
        keywords: &[
            "thermal", "temp", "cpu", "dvfs", "freq", "powerhal", "温控", "温度",
            "发热", "降频", "性能", "thermal.conf", "mtk", "rk",
        ],
        mtk_paths: &[
            "kernel*/drivers/misc/mediatek/thermal/",
            "vendor/mediatek/proprietary/hardware/thermal/",
            "vendor/mediatek/proprietary/custom/",
        ],
        rk_paths: &[
            "kernel/drivers/thermal/rockchip_thermal.c",
            "hardware/rockchip/power/",
        ],
        aosp_paths: &[
            "drivers/thermal/",
            "hardware/interfaces/thermal/",
            "hardware/interfaces/power/",
        ],
        config_keys: &[
            "thermal.conf",
            "CONFIG_ROCKCHIP_THERMAL",
            "MTK_THERMAL_PA_VIA_ATCMD",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"thermal-zones\\|trip-point\" kernel*/arch/arm64/boot/dts/",
        notes: "高温降频或关机保护阈值在 DTS thermal-zones 与用户态 thermal.conf；实时温度与温控状态见 /sys/class/thermal/。",
    },
    // --- 系统与框架 ---
    ResourceEntry {
        id: "init_rc",
        category: "系统与框架",
        title: "Init 启动脚本",
        keywords: &[
            "init", "rc", "init.rc", "rootdir", "service", "on boot", "property",
            "启动脚本", "开机启动", "权限", "chmod", "chown", "mtk", "rk", "aosp",
        ],
        mtk_paths: &["device/mediatek/common/", "vendor/mediatek/proprietary/"],
        rk_paths: &["device/rockchip/common/rootdir/"],
        aosp_paths: &["system/core/rootdir/", "system/core/init/", "device/*/*/init.*.rc"],
        config_keys: &["PRODUCT_COPY_FILES", "persist.sys.", "on property:"],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts --include=\"*.rc\" \"service \" system/core/rootdir/ device/ vendor/",
        notes: "守护进程、节点 chown/chmod 与属性触发器均在 init.*.rc；自定义 service 需与 SELinux .te 域声明配对。",
    },
    ResourceEntry {
        id: "framework_services",
        category: "系统与框架",
        title: "Android Framework 服务",
        keywords: &[
            "framework", "systemserver", "binder", "wms", "ams", "pms",
            "displaymanager", "powermanager", "框架", "系统服务", "java", "aosp",
        ],
        mtk_paths: &["vendor/mediatek/proprietary/frameworks/"],
        rk_paths: &[],
        aosp_paths: &[
            "frameworks/base/services/core/java/com/android/server/",
            "frameworks/base/core/java/",
        ],
        config_keys: &["BOOTCLASSPATH", "SYSTEMSERVERCLASSPATH"],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"class PowerManagerService\" frameworks/base/services/",
        notes: "SystemServer 核心 Java 服务所在层；修改框架 API 后注意同步更新 api/current.txt 或隐藏 API 检查。",
    },
    ResourceEntry {
        id: "systemui",
        category: "系统与框架",
        title: "SystemUI 状态栏 / 导航栏 / 下拉",
        keywords: &[
            "systemui", "statusbar", "navbar", "qs", "lockscreen", "notification",
            "状态栏", "导航栏", "下拉", "锁屏", "通知栏", "快捷开关", "aosp",
        ],
        mtk_paths: &["vendor/mediatek/proprietary/packages/apps/SystemUI/"],
        rk_paths: &[],
        aosp_paths: &["frameworks/base/packages/SystemUI/"],
        config_keys: &["config_showNavigationBar", "qemu.hw.mainkeys"],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"StatusBar\\|NavigationBar\" frameworks/base/packages/SystemUI/src/",
        notes: "隐藏/调整导航栏、电量百分比、下拉磁贴与锁屏样式优先查 SystemUI 与 overlay；单模块验证可用 m SystemUI。",
    },
    ResourceEntry {
        id: "settings",
        category: "系统与框架",
        title: "Settings 系统设置",
        keywords: &[
            "settings", "设置", "系统设置", "开发者选项", "preference",
            "settingsprovider", "aosp",
        ],
        mtk_paths: &["vendor/mediatek/proprietary/packages/apps/MtkSettings/"],
        rk_paths: &[],
        aosp_paths: &[
            "packages/apps/Settings/",
            "frameworks/base/packages/SettingsProvider/",
        ],
        config_keys: &[
            "def_screen_off_timeout",
            "def_stay_on_while_plugged_in",
            "Settings.Global",
            "Settings.System",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"def_screen_off_timeout\" frameworks/base/packages/SettingsProvider/ packages/apps/Settings/",
        notes: "出厂默认值（超时息屏、亮度、音量、语言）通常在 SettingsProvider 的 defaults.xml，而非 Settings App UI 代码。",
    },
    ResourceEntry {
        id: "launcher",
        category: "系统与框架",
        title: "Launcher 桌面",
        keywords: &[
            "launcher", "launcher3", "home", "desktop", "桌面", "图标", "抽屉", "壁纸",
            "aosp",
        ],
        mtk_paths: &["vendor/mediatek/proprietary/packages/apps/Launcher3/"],
        rk_paths: &[],
        aosp_paths: &["packages/apps/Launcher3/"],
        config_keys: &["default_workspace", "workspace.xml", "PRODUCT_PACKAGES"],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"default_workspace\" packages/apps/Launcher3/ device/",
        notes: "预置桌面图标布局在 default_workspace_*.xml；替换为第三方桌面时注意 default home 角色与冲突包清理。",
    },
    ResourceEntry {
        id: "rro_wallpaper",
        category: "系统与框架",
        title: "RRO 资源覆盖 / 默认壁纸",
        keywords: &[
            "壁纸", "默认壁纸", "wallpaper", "default_wallpaper", "rro", "overlay",
            "资源覆盖", "theme", "主题", "aosp", "mtk", "rk",
        ],
        mtk_paths: &["device/mediatek/", "vendor/mediatek/proprietary/custom/"],
        rk_paths: &["device/rockchip/common/overlay/", "device/rockchip/"],
        aosp_paths: &[
            "frameworks/base/core/res/res/drawable-nodpi/default_wallpaper.png",
            "device/*/*/overlay/",
        ],
        config_keys: &[
            "DEVICE_PACKAGE_OVERLAYS",
            "PRODUCT_PACKAGE_OVERLAYS",
            "default_wallpaper",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"PRODUCT_PACKAGE_OVERLAYS\\|DEVICE_PACKAGE_OVERLAYS\\|default_wallpaper\" device/ vendor/",
        notes: "定制默认壁纸、开关和文案优先走 overlay/RRO，避免直接改 frameworks/base 源码；注意不同 dpi 目录优先级。",
    },
    // --- 安全与分区 ---
    ResourceEntry {
        id: "preloader_partition",
        category: "安全与分区",
        title: "Preloader / 引导与分区表",
        keywords: &[
            "preloader", "scatter", "parameter", "partition", "fstab", "boot", "spl",
            "分区", "分区表", "引导", "烧录", "mtk", "rk",
        ],
        mtk_paths: &[
            "bootable/bootloader/preloader/",
            "vendor/mediatek/proprietary/bootable/bootloader/preloader/",
        ],
        rk_paths: &["device/rockchip/", "rkbin/", "rockdev/"],
        aosp_paths: &["system/core/fs_mgr/", "bootable/bootloader/"],
        config_keys: &[
            "MT*_Android_scatter.txt",
            "parameter.txt",
            "BOARD_SUPER_PARTITION_SIZE",
            "BOARD_BOOTIMAGE_PARTITION_SIZE",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"BOARD_SUPER_PARTITION_SIZE\\|CMDLINE\" device/ vendor/mediatek/proprietary/bootable/bootloader/",
        notes: "MTK 关注 preloader 与 scatter 分区表，RK 关注 parameter.txt 与 rkbin DDR loader；改分区尺寸需同步 BoardConfig 与 fstab。",
    },
    ResourceEntry {
        id: "recovery_fastboot",
        category: "安全与分区",
        title: "Recovery / Fastboot",
        keywords: &[
            "recovery", "fastboot", "mt_boot", "bootloader", "wipe", "恢复出厂",
            "刷机", "线刷", "mtk", "rk", "aosp",
        ],
        mtk_paths: &[
            "vendor/mediatek/proprietary/bootable/bootloader/lk/app/mt_boot/",
            "device/mediatek/",
        ],
        rk_paths: &["bootable/recovery/", "u-boot/drivers/usb/gadget/f_fastboot.c"],
        aosp_paths: &["bootable/recovery/", "system/core/fastboot/"],
        config_keys: &[
            "TARGET_RECOVERY_FSTAB",
            "BOARD_INCLUDE_RECOVERY_DTBO",
            "TARGET_NO_RECOVERY",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"TARGET_RECOVERY_FSTAB\\|recovery.fstab\" device/ bootable/recovery/",
        notes: "A/B 动态分区机型通常将 recovery 合入 boot/vendor_boot；进不去 recovery 重点查 misc 分区 BCB 与按键组合。",
    },
    ResourceEntry {
        id: "ota",
        category: "安全与分区",
        title: "OTA 升级",
        keywords: &[
            "ota", "update", "updater", "update_engine", "ab", "payload", "升级",
            "差分包", "全量包", "fota", "aosp",
        ],
        mtk_paths: &["vendor/mediatek/proprietary/packages/apps/SystemUpdate/"],
        rk_paths: &["device/rockchip/common/recovery/", "vendor/rockchip/common/"],
        aosp_paths: &[
            "bootable/recovery/updater/",
            "system/update_engine/",
            "build/make/tools/releasetools/",
        ],
        config_keys: &[
            "AB_OTA_UPDATER",
            "AB_OTA_PARTITIONS",
            "TARGET_OTA_ASSERT_DEVICE",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"AB_OTA_PARTITIONS\\|ota_from_target_files\" device/ build/make/tools/",
        notes: "升级校验失败先核对 fingerprint、AVB 签名密钥、分区大小以及 target_files 中 ro.product.device 断言。",
    },
    ResourceEntry {
        id: "sepolicy",
        category: "安全与分区",
        title: "SELinux / Sepolicy",
        keywords: &[
            "selinux", "sepolicy", "avc", "denied", "te", "file_contexts",
            "property_contexts", "权限", "安全策略", "mtk", "rk", "aosp",
        ],
        mtk_paths: &["device/mediatek/sepolicy/"],
        rk_paths: &["device/rockchip/common/sepolicy/"],
        aosp_paths: &["system/sepolicy/"],
        config_keys: &[
            "BOARD_SEPOLICY_DIRS",
            "BOARD_VENDOR_SEPOLICY_DIRS",
            "PRODUCT_PRIVATE_SEPOLICY_DIRS",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"BOARD_SEPOLICY_DIRS\" device/ vendor/",
        notes: "遇 avc: denied 可用 audit2allow 辅助生成最小规则，切勿在 user 版本开 permissive 或滥用违反 neverallow 的通配授权。",
    },
    ResourceEntry {
        id: "trustzone_tee",
        category: "安全与分区",
        title: "TrustZone / TEE / Keymaster",
        keywords: &[
            "tee", "trustzone", "optee", "keymaster", "keymint", "gatekeeper",
            "widevine", "安全", "加密", "keystore", "mtk", "rk",
        ],
        mtk_paths: &["vendor/mediatek/proprietary/trustzone/"],
        rk_paths: &["vendor/rockchip/common/security/", "external/rk_tee_user/"],
        aosp_paths: &["hardware/interfaces/security/keymint/", "system/keymaster/"],
        config_keys: &[
            "MTK_TEE_SUPPORT",
            "BOARD_OPTEE_SUPPORT",
            "PRODUCT_ENABLE_KEYMINT",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"BOARD_OPTEE_SUPPORT\\|MTK_TEE_SUPPORT\" device/ vendor/",
        notes: "TEE TA 签名、RPMB key 与 Widevine 证书需严格区分 debug/release 密钥，避免 Keystore 启动失败或 DRM 降级。",
    },
    ResourceEntry {
        id: "avb_verified_boot",
        category: "安全与分区",
        title: "AVB / Verified Boot / 签名",
        keywords: &[
            "avb", "vbmeta", "verified boot", "dm-verity", "sign", "签名", "校验",
            "安全启动", "key", "mtk", "rk", "aosp",
        ],
        mtk_paths: &["vendor/mediatek/proprietary/custom/", "device/mediatek/common/"],
        rk_paths: &["device/rockchip/common/security/", "device/rockchip/"],
        aosp_paths: &["external/avb/", "device/*/BoardConfig.mk"],
        config_keys: &[
            "MTK_VERIFIED_BOOT_SUPPORT",
            "BOARD_AVB_ENABLE",
            "BOARD_AVB_KEY_PATH",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"BOARD_AVB_ENABLE\\|MTK_VERIFIED_BOOT_SUPPORT\" device/ vendor/",
        notes: "推送分区文件前若开启 dm-verity/AVB，需先 adb disable-verity 并重启；量产务必替换为自有签名私钥。",
    },
    // --- 编译与配置 ---
    ResourceEntry {
        id: "project_mk",
        category: "编译与配置",
        title: "项目工程配置与板级 mk",
        keywords: &[
            "mk", "boardconfig", "projectconfig", "device.mk", "product", "板级配置",
            "项目配置", "宏", "工程", "mtk", "rk",
        ],
        mtk_paths: &[
            "device/mediatek/common/",
            "vendor/mediatek/proprietary/bootable/bootloader/lk/project/*.mk",
        ],
        rk_paths: &[
            "device/rockchip/<soc>/<board>/BoardConfig.mk",
            "device/rockchip/<soc>/<board>/",
        ],
        aosp_paths: &["device/*/BoardConfig.mk", "build/make/target/product/"],
        config_keys: &[
            "ProjectConfig.mk",
            "BoardConfig.mk",
            "TARGET_PRODUCT",
            "PRODUCT_NAME",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"PRODUCT_NAME :=\\|TARGET_BOARD_PLATFORM\" device/ vendor/mediatek/proprietary/bootable/bootloader/lk/project/",
        notes: "MTK 工程宏分散在 ProjectConfig.mk 与 lk/project/*.mk；RK 以 device/rockchip/<soc>/<board>/BoardConfig.mk 为板级总入口。",
    },
    ResourceEntry {
        id: "build_soong",
        category: "编译与配置",
        title: "编译入口 / Android.bp / Build 规则",
        keywords: &[
            "build", "soong", "make", "bp", "android.bp", "android.mk", "envsetup",
            "lunch", "编译", "构建", "ninja", "aosp",
        ],
        mtk_paths: &["vendor/mediatek/proprietary/build/"],
        rk_paths: &["device/rockchip/common/build/"],
        aosp_paths: &["build/make/", "build/soong/", "Android.bp", "Android.mk"],
        config_keys: &[
            "soong_namespace",
            "Android.bp",
            "Android.mk",
            "PRODUCT_SOONG_NAMESPACES",
        ],
        search_hint: "rg -g '!out' -g '!out_sys' -g '!.git' -g '!prebuilts' -g 'Android.bp' \"cc_binary|android_app\" .",
        notes: "切勿在根目录直接裸跑 grep -r，否则会扫到 out/.module_paths/files.db 巨型 JSON；务必排除 out/、out_sys/、.git/、prebuilts/。",
    },
    ResourceEntry {
        id: "prebuilt_apk_vendor",
        category: "编译与配置",
        title: "预装 APK / Vendor 分区 / 权限",
        keywords: &[
            "apk", "prebuilt", "vendor", "permissions", "priv-app", "预装", "内置应用",
            "权限", "白名单", "xml", "mtk", "rk", "aosp",
        ],
        mtk_paths: &[
            "vendor/mediatek/proprietary/packages/",
            "vendor/*/*/prebuilts/",
        ],
        rk_paths: &["device/rockchip/common/apps/", "vendor/rockchip/common/apps/"],
        aosp_paths: &[
            "vendor/*/*/prebuilts/",
            "etc/permissions/",
            "frameworks/base/data/etc/",
        ],
        config_keys: &[
            "PRODUCT_PACKAGES",
            "BUILD_PREBUILT",
            "privapp-permissions",
            "PRODUCT_COPY_FILES",
        ],
        search_hint: "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts \"PRODUCT_PACKAGES\" device/ vendor/",
        notes: "内置 priv-app 特权应用必须在 etc/permissions/privapp-permissions-*.xml 配置权限白名单，否则开机可能触发 enforce 崩溃。",
    },
];

const CURATED_OVERVIEW_IDS: &[&str] = &[
    "lk_logo",
    "bootanimation",
    "dts",
    "defconfig",
    "lk_lcm",
    "kernel_panel",
    "touchscreen",
    "audio_hal",
    "camera_hal",
    "charger_battery",
    "preloader_partition",
    "init_rc",
    "sepolicy",
    "framework_services",
    "rro_wallpaper",
    "project_mk",
];

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

fn contains_with_boundary(haystack: &str, needle: &str) -> (bool, bool) {
    if needle.is_empty() {
        return (false, false);
    }
    let mut found_any = false;
    let mut start = 0;
    let needle_is_ascii = needle.is_ascii();
    while let Some(pos) = haystack[start..].find(needle) {
        found_any = true;
        let abs = start + pos;
        let end = abs + needle.len();
        if !needle_is_ascii {
            return (true, true);
        }
        let left_ok = abs == 0 || !is_word_byte(haystack.as_bytes()[abs - 1]);
        let right_ok = end == haystack.len() || !is_word_byte(haystack.as_bytes()[end]);
        if left_ok && right_ok {
            return (true, true);
        }
        let step = haystack[abs..].chars().next().map_or(1, char::len_utf8);
        start = abs + step;
    }
    (found_any, false)
}

fn score_text_field(
    raw: &str,
    token: &str,
    exact_w: u32,
    boundary_w: u32,
    substr_w: u32,
    allow_plain_sub: bool,
) -> u32 {
    let lower = raw.to_lowercase();
    if lower == token {
        return exact_w;
    }
    let (any, boundary) = contains_with_boundary(&lower, token);
    if boundary {
        boundary_w
    } else if any && allow_plain_sub {
        substr_w
    } else {
        0
    }
}

fn score_slice_best(
    items: &[&str],
    token: &str,
    exact_w: u32,
    boundary_w: u32,
    substr_w: u32,
    allow_plain_sub: bool,
) -> u32 {
    items
        .iter()
        .map(|s| score_text_field(s, token, exact_w, boundary_w, substr_w, allow_plain_sub))
        .max()
        .unwrap_or(0)
}

fn score_paths(paths: &[&str], token: &str, allow_plain_sub: bool) -> u32 {
    let mut best = 0u32;
    for path in paths {
        let s = score_text_field(path, token, 40, 30, 10, allow_plain_sub);
        if s > best {
            best = s;
        }
    }
    best
}

fn score_entry_for_token(entry: &ResourceEntry, token: &str) -> u32 {
    let allow_plain_sub = !token.is_ascii() || token.len() > 2;
    let mut score = 0u32;

    score += score_text_field(entry.title, token, 160, 75, 40, allow_plain_sub);
    score += score_text_field(entry.id, token, 140, 65, 30, allow_plain_sub);
    score += score_slice_best(entry.keywords, token, 130, 60, 30, allow_plain_sub);
    score += score_slice_best(entry.config_keys, token, 120, 55, 25, allow_plain_sub);
    score += score_text_field(entry.category, token, 90, 45, 35, allow_plain_sub);

    score += score_paths(entry.mtk_paths, token, allow_plain_sub);
    score += score_paths(entry.rk_paths, token, allow_plain_sub);
    score += score_paths(entry.aosp_paths, token, allow_plain_sub);

    if (token == "rk" || token == "rockchip")
        && entry.rk_paths.iter().any(|p| {
            let low = p.to_lowercase();
            low.contains("rockchip") || contains_with_boundary(&low, "rk").1
        })
    {
        score += 40;
    }
    if (token == "mtk" || token == "mediatek")
        && entry.mtk_paths.iter().any(|p| {
            let low = p.to_lowercase();
            low.contains("mediatek") || contains_with_boundary(&low, "mtk").1
        })
    {
        score += 40;
    }

    score
}

pub(crate) fn search_resources(query: &str) -> Vec<&'static ResourceEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        let mut overview = Vec::with_capacity(CURATED_OVERVIEW_IDS.len());
        for id in CURATED_OVERVIEW_IDS {
            if let Some(entry) = RESOURCE_ENTRIES.iter().find(|e| e.id == *id) {
                overview.push(entry);
            }
        }
        return overview;
    }

    let tokens: Vec<String> = trimmed
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .collect();
    if tokens.is_empty() {
        return Vec::new();
    }

    let mut scored: Vec<(u32, usize, &'static ResourceEntry)> = Vec::new();
    for (idx, entry) in RESOURCE_ENTRIES.iter().enumerate() {
        let mut total = 0u32;
        let mut matched = 0usize;
        for token in &tokens {
            let s = score_entry_for_token(entry, token);
            if s > 0 {
                total += s;
                matched += 1;
            }
        }
        if matched > 0 {
            if tokens.len() > 1 && matched == tokens.len() {
                total += 200;
            }
            scored.push((total, idx, entry));
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, entry)| entry).collect()
}

#[cfg(test)]
mod tests {
    use super::{
        RESOURCE_ENTRIES, SAFE_GREP_TEMPLATE, append_hint, describe_path, search_resources,
    };
    use std::collections::HashSet;

    #[test]
    fn recognizes_aosp_mtk_and_rk_layers() {
        let mtk = describe_path("/mnt/vd2_hdd30t_raid5/Y24T/operation/alps/vendor/mediatek/proprietary/hardware/audio/foo.cpp").unwrap();
        assert_eq!((mtk.platform, mtk.badge), ("MTK", "音频 HAL"));

        let rk_hal = describe_path("/mnt/rk/RK356x/AN17/operation/android/hardware/rockchip/hwcomposer/drm.cpp").unwrap();
        assert_eq!((rk_hal.platform, rk_hal.badge), ("RK", "显示 HWC"));

        let rk_dts = describe_path("kernel-5.10/arch/arm64/boot/dts/rockchip/rk3568-evb.dts").unwrap();
        assert_eq!((rk_dts.platform, rk_dts.badge), ("RK", "设备树 DTS"));

        let rk_uboot = describe_path("/mnt/rk/RK356x/u-boot/drivers/video").unwrap();
        assert_eq!((rk_uboot.platform, rk_uboot.badge), ("引导", "U-Boot"));

        let rk_out = describe_path("/mnt/rk/RK3588/rockdev/update.img").unwrap();
        assert_eq!((rk_out.platform, rk_out.badge), ("RK", "镜像产物"));

        let aosp = describe_path("frameworks/base/services/core/java/com/android/server/power/ShutdownThread.java").unwrap();
        assert_eq!((aosp.platform, aosp.badge), ("AOSP", "SystemServer"));

        let out_hal = describe_path("out_hal/soong/development/ide/compdb/compile_commands.json").unwrap();
        assert_eq!((out_hal.platform, out_hal.badge), ("产物", "HAL 编译输出"));
    }

    #[test]
    fn anchored_dirs_avoid_ordinary_repo_false_positives() {
        assert!(describe_path("C:/Users/dev/ForgeTerm/crates/app/src/main.rs").is_none());
        assert!(describe_path("/home/dev/webapp/vendor/lodash.js").is_none());
        assert!(describe_path("/home/dev/project/build/output.txt").is_none());
        let aosp_vendor = describe_path("/mnt/alps/vendor").unwrap();
        assert_eq!((aosp_vendor.platform, aosp_vendor.badge), ("厂商", "私有/定制层"));
    }

    #[test]
    fn append_hint_is_noop_when_disabled() {
        let path = "frameworks/base/services/foo.java";
        assert_eq!(append_hint(path.into(), path, false), path);
        let with_hint = append_hint(path.into(), path, true);
        assert!(with_hint.contains("[AOSP] SystemServer"));
    }

    #[test]
    fn resource_atlas_integrity_and_safe_commands() {
        assert!(RESOURCE_ENTRIES.len() >= 36);
        assert!(SAFE_GREP_TEMPLATE.contains("--exclude-dir=out"));
        assert!(SAFE_GREP_TEMPLATE.contains("--exclude-dir=out_sys"));
        assert!(SAFE_GREP_TEMPLATE.contains("--exclude-dir=.git"));
        assert!(SAFE_GREP_TEMPLATE.contains("--exclude-dir=prebuilts"));

        let mut ids = HashSet::new();
        for entry in RESOURCE_ENTRIES {
            assert!(ids.insert(entry.id), "duplicate id: {}", entry.id);
            assert!(!entry.search_hint.is_empty());
            assert!(
                entry.search_hint.contains("--exclude-dir=out")
                    || entry.search_hint.contains("'!out'"),
                "unsafe search_hint in {}: {}",
                entry.id,
                entry.search_hint
            );
            assert!(
                entry.search_hint.contains("--exclude-dir=out_sys")
                    || entry.search_hint.contains("'!out_sys'"),
                "missing out_sys exclusion in {}: {}",
                entry.id,
                entry.search_hint
            );
            assert!(!entry.search_hint.contains("files.db"));
        }
    }

    #[test]
    fn search_resources_empty_returns_curated_overview() {
        let empty = search_resources("");
        let ws = search_resources("   ");
        assert!(!empty.is_empty());
        assert_eq!(empty, ws);
        assert!(empty.iter().any(|e| e.id == "lk_logo"));
        assert!(empty.iter().any(|e| e.id == "dts"));
        assert!(empty.iter().any(|e| e.id == "audio_hal"));
    }

    #[test]
    fn search_resources_wallpaper_finds_lk_logo_and_rro_wallpaper() {
        let hits = search_resources("壁纸");
        let top_ids: Vec<&str> = hits.iter().take(3).map(|e| e.id).collect();
        assert!(top_ids.contains(&"lk_logo"), "top hits: {top_ids:?}");
        assert!(top_ids.contains(&"rro_wallpaper"), "top hits: {top_ids:?}");
    }

    #[test]
    fn search_resources_audio_and_dts_rank_expected_entries() {
        let en = search_resources("audio");
        let zh = search_resources("音频");
        assert!(en.iter().take(3).any(|e| e.id == "audio_hal"));
        assert_eq!(zh.first().map(|e| e.id), Some("audio_hal"));

        let dts = search_resources("dts");
        let first = dts.first().expect("dts entry should match");
        assert_eq!(first.id, "dts");
        assert!(first.mtk_paths.iter().any(|p| p.contains("mediatek")));
        assert!(first.rk_paths.iter().any(|p| p.contains("rockchip")));
    }

    #[test]
    fn search_resources_rk_and_mtk_rank_cleanly() {
        let rk = search_resources("rk");
        assert!(!rk.is_empty());
        assert!(
            !rk.iter().any(|e| e.id == "framework_services"),
            "framework_services should not false-match 'rk'"
        );
        assert!(
            rk.iter()
                .take(10)
                .all(|e| e.rk_paths.iter().any(|p| p.contains("rockchip") || p.contains("rk")))
        );

        let mtk = search_resources("mtk");
        assert!(!mtk.is_empty());
        assert!(
            mtk.iter()
                .take(10)
                .all(|e| e.mtk_paths.iter().any(|p| p.contains("mediatek") || p.contains("mtk")))
        );

        let combo = search_resources("mtk logo");
        assert_eq!(combo.first().map(|e| e.id), Some("lk_logo"));
    }
}
