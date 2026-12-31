use super::ResourceEntry;

pub(super) const ENTRIES: &[ResourceEntry] = &[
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
];
