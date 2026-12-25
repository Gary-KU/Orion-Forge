use super::*;

fn check(file: &str, line: &str, tokens: &[(&str, u32)]) {
    let runs = highlight_for_path(Path::new(file), line);
    assert_eq!(
        runs.iter().map(|(s, _)| s.as_str()).collect::<String>(),
        line
    );
    assert!(runs.windows(2).all(|pair| pair[0].1 != pair[1].1));
    for &(piece, color) in tokens {
        assert!(
            runs.iter().any(|(s, c)| *c == color && s == piece),
            "{piece:?} in {runs:?}"
        );
    }
}

#[test]
fn embedded_c_and_cpp() {
    check(
        "linux/driver.h",
        "\t#include <stdint.h>",
        &[("#include", KEYWORD), ("<stdint.h>", STRING)],
    );
    check(
        "board.c",
        "volatile uint32_t mask = readl(0x1FUL); // 寄存器",
        &[
            ("volatile", STORAGE),
            ("uint32_t", TYPE),
            ("readl", FUNCTION),
            ("0x1FUL", NUMBER),
            ("// 寄存器", COMMENT),
        ],
    );
    check(
        "src/io.HPP",
        "template<typename T> constexpr T get() { /*...*/ }",
        &[
            ("template", KEYWORD),
            ("typename", KEYWORD),
            ("constexpr", KEYWORD),
            ("get", FUNCTION),
            ("/*...*/", COMMENT),
        ],
    );
    check("io.C", "namespace io {}", &[("namespace", KEYWORD)]);
}

#[test]
fn hashes_and_division_are_language_specific() {
    check(
        ".bashrc",
        r#"if test $# -gt 0; then echo 'a#b' ${var#pre} # ok"#,
        &[
            ("if", KEYWORD),
            ("test", FUNCTION),
            ("$#", TYPE),
            ("then", KEYWORD),
            ("'a#b'", STRING),
            ("${var#pre}", TYPE),
            ("# ok", COMMENT),
        ],
    );
    check(
        "build.sh",
        "echo foo#bar $HOME",
        &[(" foo#bar ", TEXT), ("$HOME", TYPE)],
    );
    check(
        "demo.py",
        r##"def 计算(x): return x // 2 + f"#{x}" # 后"##,
        &[
            ("def", KEYWORD),
            ("计算", FUNCTION),
            ("return", KEYWORD),
            (" x // ", TEXT),
            ("2", NUMBER),
            (r##"f"#{x}""##, STRING),
            ("# 后", COMMENT),
        ],
    );
    check(
        "demo.pyi",
        "@api.route('/v1')",
        &[("@api.route", FUNCTION), ("'/v1'", STRING)],
    );
}

#[test]
fn structured_config_keys_strings_comments_and_values() {
    check(
        "a.JSON",
        r#"{"url":"https://x/#","flag":true,"n":-2.1e-3,"x":null}"#,
        &[
            (r#""url""#, FUNCTION),
            (r#""https://x/#""#, STRING),
            ("true", NUMBER),
            ("-2.1e-3", NUMBER),
            ("null", NUMBER),
        ],
    );
    check(
        "Cargo.toml",
        "[[bin]] # tool",
        &[("[[bin]]", TYPE), ("# tool", COMMENT)],
    );
    check(
        "user.toml",
        "font-size\t= 12 # px",
        &[("font-size", FUNCTION), ("12", NUMBER), ("# px", COMMENT)],
    );
    check(
        "ci.yml",
        "  - run: 'a # b' # test",
        &[
            ("-", KEYWORD),
            ("run", FUNCTION),
            ("'a # b'", STRING),
            ("# test", COMMENT),
        ],
    );
    check(
        "a.yaml",
        "enabled: &default true",
        &[("enabled", FUNCTION), ("&default", TYPE), ("true", NUMBER)],
    );
    assert!(
        !highlight_for_path(Path::new("a.yaml"), "url: https://x/#a")
            .iter()
            .any(|(_, c)| *c == COMMENT)
    );
}

#[test]
fn markdown_headings_lists_and_inline_content() {
    check("Readme.md", "## 说明", &[("## 说明", KEYWORD)]);
    check(
        "doc.markdown",
        "1. [文档](src/) `fn()` **粗体**",
        &[
            ("1.", KEYWORD),
            ("[文档](src/)", FUNCTION),
            ("`fn()`", STRING),
            ("**粗体**", KEYWORD),
        ],
    );
    check("test.md", "```bash", &[("```bash", TYPE)]);
}

#[test]
fn kernel_headers_macros_and_fdt_preprocessing() {
    for file in ["driver.h", "pin.c", "board.cc", "io.cpp", "lib.hpp"] {
        check(
            file,
            "# define rk_gpio(x) ((u32)(x))",
            &[("# define", KEYWORD), ("rk_gpio", MACRO), ("u32", TYPE)],
        );
        check(
            file,
            "#if defined(CONFIG_ARCH_ROCKCHIP)",
            &[
                ("#if", KEYWORD),
                ("defined", STORAGE),
                ("CONFIG_ARCH_ROCKCHIP", MACRO),
            ],
        );
    }
    check(
        "board.c",
        "void __iomem *base = devm_ioremap_resource(dev, res);",
        &[("__iomem", TYPE), ("devm_ioremap_resource", FUNCTION)],
    );
    check(
        "ali14xx.c",
        "outReg(regTab[i].reg1, drive->name, ALI_NUM_PORTS, (__u32)val);",
        &[
            ("outReg", FUNCTION),
            ("reg1", FIELD),
            ("name", FIELD),
            ("ALI_NUM_PORTS", MACRO),
            ("__u32", TYPE),
        ],
    );
    check(
        "ali14xx.c",
        " * Auto-detect the IDE controller port.",
        &[("* Auto-detect the IDE controller port.", COMMENT)],
    );
    assert!(
        !highlight_for_path(Path::new("ali14xx.c"), "*ptr = val;")
            .iter()
            .any(|(_, c)| *c == COMMENT)
    );
    for file in ["rk3566.dts", "rk356x.dtsi", "panel.DTSO"] {
        check(
            file,
            "#include <dt-bindings/gpio/gpio.h>",
            &[("#include", KEYWORD), ("<dt-bindings/gpio/gpio.h>", STRING)],
        );
        check(file, "/dts-v1/;", &[("/dts-v1/", KEYWORD)]);
        check(
            file,
            "\tuart2: serial@fe660000 { /* 串口 */",
            &[
                ("uart2", TYPE),
                ("serial@fe660000", FUNCTION),
                ("/* 串口 */", COMMENT),
            ],
        );
        check(
            file,
            "#address-cells = <2>;",
            &[("#address-cells", KEYWORD), ("2", NUMBER)],
        );
        check(
            file,
            "rockchip,pins = <1 RK_PB1 RK_FUNC_GPIO &pcfg_pull_up>;",
            &[
                ("rockchip,pins", KEYWORD),
                ("RK_PB1", TYPE),
                ("&pcfg_pull_up", TYPE),
            ],
        );
        check(
            file,
            r#"&uart2 { status = "okay"; };"#,
            &[("&uart2", TYPE), ("status", KEYWORD), (r#""okay""#, STRING)],
        );
        check(
            file,
            "remote-endpoint = <&{/soc/serial@fe660000}>;",
            &[
                ("remote-endpoint", KEYWORD),
                ("&{/soc/serial@fe660000}", TYPE),
            ],
        );
        check(file, "gpio-controller;", &[("gpio-controller", KEYWORD)]);
    }
}

#[test]
fn linux_build_variables_targets_and_automatic_parameters() {
    for file in [
        "Makefile",
        "scripts/Makefile.lib",
        "Kbuild",
        "drivers/chip.mk",
    ] {
        check(
            file,
            "CROSS_COMPILE ?= aarch64-linux-gnu-",
            &[("CROSS_COMPILE", TYPE)],
        );
        check(
            file,
            "obj-$(CONFIG_PWM_ROCKCHIP) += pwm-rockchip.o",
            &[("$(CONFIG_PWM_ROCKCHIP)", TYPE)],
        );
        check(file, "%.o: %.c", &[("%.o", FUNCTION)]);
        check(
            file,
            "\t$(CC) $(call flags,$(ARCH)) -c $< -o $@ # build",
            &[
                ("$(CC)", TYPE),
                ("$(call flags,$(ARCH))", TYPE),
                ("$<", TYPE),
                ("$@", TYPE),
                ("# build", COMMENT),
            ],
        );
        check(
            file,
            "include $(srctree)/scripts/Makefile.lib",
            &[("include", KEYWORD), ("$(srctree)", TYPE)],
        );
    }
    for file in ["build.sh", "run.bash"] {
        check(
            file,
            r#"echo "$ARCH/${BOARD:-${DEFAULT}} # ok" '$HOME' # done"#,
            &[
                ("$ARCH", TYPE),
                ("${BOARD:-${DEFAULT}}", TYPE),
                ("'$HOME'", STRING),
                ("# done", COMMENT),
            ],
        );
        check(
            file,
            r#"printf "\$literal" "$1" $?"#,
            &[(r#""\$literal""#, STRING), ("$1", TYPE), ("$?", TYPE)],
        );
    }
}

#[test]
fn kernel_configuration_and_toml_table_comments() {
    for file in ["arch/arm64/Kconfig", "Kconfig.debug"] {
        check(
            file,
            "menuconfig ARCH_ROCKCHIP",
            &[("menuconfig", KEYWORD), ("ARCH_ROCKCHIP", TYPE)],
        );
        check(
            file,
            "\tdepends on OF && ARM64",
            &[("depends", KEYWORD), ("on", KEYWORD), ("ARM64", TYPE)],
        );
        check(
            file,
            r#"tristate "GPIO #2" if GPIOLIB"#,
            &[
                ("tristate", TYPE),
                (r#""GPIO #2""#, STRING),
                ("if", KEYWORD),
            ],
        );
    }
    for file in [
        "arch/arm64/configs/rk3566_defconfig",
        ".config",
        "defconfig",
    ] {
        check(
            file,
            "CONFIG_ROCKCHIP_IOMMU=m",
            &[("CONFIG_ROCKCHIP_IOMMU", TYPE), ("m", NUMBER)],
        );
        check(
            file,
            r#"CONFIG_LOCALVERSION="-开发板""#,
            &[(r#""-开发板""#, STRING)],
        );
        check(
            file,
            "# CONFIG_DEBUG_INFO is not set",
            &[("# CONFIG_DEBUG_INFO is not set", COMMENT)],
        );
    }
    check(
        "Cargo.toml",
        r#"[[target."spi]0"]] # [note]"#,
        &[(r#"[[target."spi]0"]]"#, TYPE), ("# [note]", COMMENT)],
    );
}

#[test]
fn arbitrary_clips_of_linux_fragments_are_lossless() {
    for file in [
        "board.c",
        "board.H",
        "file.cc",
        "board.dts",
        "board.dtsi",
        "Makefile",
        "Kconfig",
        "rk3566_defconfig",
        "build.sh",
        "x.py",
        "a.json",
        "a.yaml",
        "a.toml",
        "说明.md",
    ] {
        let line = "\t# &{路径} $($(A))\"é\u{301}\\\"${x:-$#}🦀\"/*\r\n";
        for (start, _) in line.char_indices() {
            for (end, _) in line.char_indices().skip_while(|&(i, _)| i < start) {
                check(file, &line[start..end], &[]);
            }
            check(file, &line[start..], &[]);
        }
    }
}

#[test]
fn incomplete_visible_fragments_always_round_trip() {
    let line = "\t'📚\\\" /*注释*/ {{\t${#a} @_ é\u{301} ` [x](🚀) -2.3e-4 /* \"\"\"";
    for ext in [
        "c", "cpp", "sh", "py", "json", "toml", "yml", "md", "rs", "css", "txt",
    ] {
        let file = format!("file.{ext}");
        check(&file, "", &[]);
        for (offset, _) in line.char_indices() {
            check(&file, &line[..offset], &[]);
            check(&file, &line[offset..], &[]);
        }
    }
    assert_eq!(
        highlight_for_path(Path::new("plain.txt"), line),
        highlight(line)
    );
}
