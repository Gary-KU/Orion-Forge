use super::{Rule, hint};

// Ordered from most specific (vendor/SoC/subsystem) to broader AOSP layers.
pub(super) const SEGMENT_RULES: &[Rule] = &[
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
pub(super) const DISTINCTIVE_DIRS: &[Rule] = &[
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
pub(super) const ANCHORED_DIRS: &[Rule] = &[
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
