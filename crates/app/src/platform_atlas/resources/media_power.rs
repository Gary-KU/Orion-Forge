use super::ResourceEntry;

pub(super) const ENTRIES: &[ResourceEntry] = &[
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
];
