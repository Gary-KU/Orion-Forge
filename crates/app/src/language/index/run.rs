use super::*;
mod aosp;
mod dispatch;
mod executor;
mod fallback;
mod finish;
mod replay;
#[cfg(debug_assertions)]
mod smoke;

// Only work items with a new explicit grant can reach deployment. The
// manifest is pinned across the dialog and verified again before any SSH.
enum Work {
    InstallAgent,
    Deploy(Bundle, Arc<AtomicU64>),
    Remove(Tool, String),
    Query(Query),
    Definition(
        String,
        String,
        Option<(SyntaxInput, usize, usize)>,
        Option<rpc::Navigation>,
    ),
}
enum Output {
    Changed {
        note: &'static str,
        reprobe: bool,
        agent_installed: bool,
    },
    Probed(Option<bootstrap::Check>, Result<(Catalog, String), String>),
    Indexed(String, String),
    Hits(Matches),
    Rename(rpc::RenamePlan),
}

fn is_aosp_hint_error(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::DatabaseMissing | ErrorCode::DatabaseInvalid | ErrorCode::CompileEntryMissing
    )
}

fn is_cpp_path(path: &str) -> bool {
    rpc::preferred(path) == Provider::Clangd
}

fn local_catalog(report: Box<Report>) -> (Catalog, String) {
    let mut bundles = Vec::new();
    let mut warnings = Vec::new();
    match layout::config_directory() {
        Ok(dir) => {
            for t in [Tool::Clangd, Tool::Ctags, Tool::Jdtls] {
                match install::available(&dir, t.name(), &report.arch) {
                    Ok(Some(b)) => bundles.push(b),
                    Ok(None) => {}
                    Err(e) => warnings.push(format!("{} · {e}", t.name())),
                }
            }
        }
        Err(e) => warnings.push(e),
    }
    (Catalog { report, bundles }, warnings.join(" · "))
}

impl Workspace {
    pub(super) fn refresh_local_catalog(&mut self) {
        if let Some(i) = self.tool_desk_index()
            && let Some(d) = self.tabs[i].desk_mut()
            && let Some(current) = d.index.catalog.take()
        {
            let (updated, warnings) = local_catalog(current.report);
            d.index.catalog = Some(updated);
            if !warnings.is_empty() {
                self.index_status(warnings, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ErrorCode, is_aosp_hint_error, is_cpp_path};

    #[test]
    fn aosp_hint_error_only_matches_compdb_codes() {
        assert!(is_aosp_hint_error(ErrorCode::DatabaseMissing));
        assert!(is_aosp_hint_error(ErrorCode::DatabaseInvalid));
        assert!(is_aosp_hint_error(ErrorCode::CompileEntryMissing));
        assert!(!is_aosp_hint_error(ErrorCode::Other));
        assert!(!is_aosp_hint_error(ErrorCode::AgentNotInstalled));
        assert!(!is_aosp_hint_error(ErrorCode::AgentUnavailable));
    }

    #[test]
    fn is_cpp_path_excludes_java_and_other_languages() {
        assert!(is_cpp_path("drivers/gpu/msm.c"));
        assert!(is_cpp_path("include/foo.hpp"));
        assert!(!is_cpp_path("src/Main.java"));
        assert!(!is_cpp_path("src/Main.kt"));
        assert!(!is_cpp_path("aidl/IFoo.aidl"));
        assert!(!is_cpp_path("src/lib.rs"));
    }
}
