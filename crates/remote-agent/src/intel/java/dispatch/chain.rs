//! Cached cross-file resolution for fluent/chained Java and Kotlin method calls.

use super::aosp::try_aosp_service_or_aidl;
use super::chain_parse::{ReceiverChain, extract_method_return_type};
use super::io::{MAX_SUPERTYPE_DEPTH, MAX_SUPERTYPE_READS, push_symbol, read_safe_text};
use super::receiver::infer_receiver_types;
use super::supertypes::extract_supertypes;
use crate::index::{Matches, Provider};
use crate::intel::java::{fallback, imports};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

type CachedTypeFile = (PathBuf, String, imports::JavaImports, bool);

struct ChainLoader<'a> {
    root: &'a Path,
    source_roots: &'a [PathBuf],
    cache: HashMap<PathBuf, Option<CachedTypeFile>>,
    reads: usize,
    cancel: &'a dyn Fn() -> bool,
}

impl<'a> ChainLoader<'a> {
    fn new(root: &'a Path, source_roots: &'a [PathBuf], cancel: &'a dyn Fn() -> bool) -> Self {
        Self {
            root,
            source_roots,
            cache: HashMap::new(),
            reads: 0,
            cancel,
        }
    }

    fn load(&mut self, cand: &Path) -> Option<&CachedTypeFile> {
        if (self.cancel)() || !cand.starts_with(self.root) || !cand.is_file() {
            return None;
        }
        let canon = fs::canonicalize(cand).ok()?;
        if !self.cache.contains_key(&canon) {
            if self.reads >= MAX_SUPERTYPE_READS {
                return None;
            }
            self.reads += 1;
            let entry = read_safe_text(self.root, cand).map(|src| {
                let is_kt = cand.extension().is_some_and(|e| {
                    e.eq_ignore_ascii_case("kt") || e.eq_ignore_ascii_case("kts")
                });
                let imps = imports::parse_imports(&src);
                (cand.to_path_buf(), src, imps, is_kt)
            });
            self.cache.insert(canon.clone(), entry);
        }
        self.cache.get(&canon).and_then(Option::as_ref)
    }

    fn find_return_type(
        &mut self,
        start_type: &str,
        start_imports: &imports::JavaImports,
        method: &str,
    ) -> Option<(String, imports::JavaImports)> {
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        queue.push_back((0usize, start_type.to_owned(), start_imports.clone()));

        while let Some((depth, cur_type, cur_imports)) = queue.pop_front() {
            if (self.cancel)() || self.reads >= MAX_SUPERTYPE_READS {
                return None;
            }
            let rel_paths = imports::candidate_relative_paths(&cur_type, &cur_imports);
            for base in self.source_roots {
                for rel in &rel_paths {
                    if (self.cancel)() {
                        return None;
                    }
                    let cand = base.join(rel);
                    if !cand.starts_with(self.root) || !cand.is_file() {
                        continue;
                    }
                    let Ok(canon) = fs::canonicalize(&cand) else {
                        continue;
                    };
                    if !visited.insert(canon) {
                        continue;
                    }
                    let Some((_, src, file_imports, is_kt)) = self.load(&cand) else {
                        continue;
                    };
                    if let Some(ret_ty) = extract_method_return_type(src, method, *is_kt) {
                        return Some((ret_ty, file_imports.clone()));
                    }
                    if depth < MAX_SUPERTYPE_DEPTH {
                        for sup in extract_supertypes(src, *is_kt) {
                            queue.push_back((depth + 1, sup, file_imports.clone()));
                        }
                    }
                }
            }
        }
        None
    }

    fn find_symbol(
        &mut self,
        start_type: &str,
        start_imports: &imports::JavaImports,
        symbol: &str,
    ) -> Option<(PathBuf, u32, String, String)> {
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        queue.push_back((0usize, start_type.to_owned(), start_imports.clone()));

        while let Some((depth, cur_type, cur_imports)) = queue.pop_front() {
            if (self.cancel)() || self.reads >= MAX_SUPERTYPE_READS {
                return None;
            }
            let rel_paths = imports::candidate_relative_paths(&cur_type, &cur_imports);
            for base in self.source_roots {
                for rel in &rel_paths {
                    if (self.cancel)() {
                        return None;
                    }
                    let cand = base.join(rel);
                    if !cand.starts_with(self.root) || !cand.is_file() {
                        continue;
                    }
                    let Ok(canon) = fs::canonicalize(&cand) else {
                        continue;
                    };
                    if !visited.insert(canon) {
                        continue;
                    }
                    let Some((resolved_path, src, file_imports, is_kt)) = self.load(&cand) else {
                        continue;
                    };
                    if let Some(hit) = fallback::find_same_file_match(src, symbol, resolved_path) {
                        return Some((resolved_path.clone(), hit.line, cur_type, src.clone()));
                    }
                    if depth < MAX_SUPERTYPE_DEPTH {
                        for sup in extract_supertypes(src, *is_kt) {
                            queue.push_back((depth + 1, sup, file_imports.clone()));
                        }
                    }
                }
            }
        }
        None
    }
}

pub(super) fn try_receiver_chain(
    root: &Path,
    (file_path, text, is_kotlin): (&Path, &str, bool),
    parsed: &imports::JavaImports,
    source_roots: &[PathBuf],
    (chain, symbol, row): (&ReceiverChain, &str, usize),
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if cancel() || chain.calls.is_empty() {
        return None;
    }

    let mut loader = ChainLoader::new(root, source_roots, cancel);

    if chain.base == "this" {
        let mut cur_type = extract_method_return_type(text, &chain.calls[0], is_kotlin)?;
        let mut cur_imports = parsed.clone();
        for call in &chain.calls[1..] {
            if cancel() {
                return None;
            }
            let (next_ty, next_imports) = loader.find_return_type(&cur_type, &cur_imports, call)?;
            cur_type = next_ty;
            cur_imports = next_imports;
        }
        if let Some((path, line, owner_type, src)) =
            loader.find_symbol(&cur_type, &cur_imports, symbol)
        {
            let mut items = Vec::new();
            push_symbol(&mut items, root, &path, line, symbol, &src);
            if !items.is_empty() {
                return Some(Matches {
                    source: Provider::Jdtls,
                    fallback: None,
                    note: format!("Java/Kotlin 链式调用定位（{owner_type}.{symbol}，免 JDT LS）"),
                    items,
                });
            }
        }
        return None;
    }

    let initial_states: Vec<(String, imports::JavaImports)> = if chain.base == "super" {
        extract_supertypes(text, is_kotlin)
            .into_iter()
            .map(|sup| (sup, parsed.clone()))
            .collect()
    } else {
        let mut type_candidates = infer_receiver_types(text, &chain.base, row, is_kotlin);
        if type_candidates.is_empty()
            && chain
                .base
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_uppercase)
        {
            type_candidates.push(chain.base.clone());
        }
        type_candidates
            .into_iter()
            .map(|ty| (ty, parsed.clone()))
            .collect()
    };

    for (start_type, start_imports) in initial_states {
        if cancel() {
            return None;
        }
        let mut cur_type = start_type.clone();
        let mut cur_imports = start_imports;
        let mut ok = true;
        for call in &chain.calls {
            if cancel() {
                return None;
            }
            let Some((next_ty, next_imports)) =
                loader.find_return_type(&cur_type, &cur_imports, call)
            else {
                ok = false;
                break;
            };
            cur_type = next_ty;
            cur_imports = next_imports;
        }
        if !ok {
            continue;
        }
        if let Some((path, line, owner_type, src)) =
            loader.find_symbol(&cur_type, &cur_imports, symbol)
        {
            let mut items = Vec::new();
            push_symbol(&mut items, root, &path, line, symbol, &src);
            if !items.is_empty() {
                let note = if owner_type == start_type {
                    format!("Java/Kotlin 链式调用定位（{owner_type}.{symbol}，免 JDT LS）")
                } else {
                    format!(
                        "Java/Kotlin 链式调用定位（{start_type} → {owner_type}.{symbol}，免 JDT LS）"
                    )
                };
                return Some(Matches {
                    source: Provider::Jdtls,
                    fallback: None,
                    note,
                    items,
                });
            }
        }
        if let Some(svc_res) = try_aosp_service_or_aidl(
            root,
            file_path,
            source_roots,
            &cur_imports,
            &cur_type,
            symbol,
            cancel,
        ) {
            return Some(svc_res);
        }
    }
    let _ = file_path;
    None
}
