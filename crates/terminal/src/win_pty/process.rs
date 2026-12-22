//! CreateProcessW with one explicit pseudoconsole attribute and no inherited
//! handles. Stable std::process doesn't expose spawn_with_attributes yet.
use super::{Arc, AsRawHandle, ChildKiller, FromRawHandle, HPCON, Path, io, null_mut};
use std::{
    env,
    ffi::OsStr,
    os::windows::{ffi::OsStrExt, io::OwnedHandle},
    path::PathBuf,
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    System::Threading::{
        CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
        EXTENDED_STARTUPINFO_PRESENT, INFINITE, InitializeProcThreadAttributeList,
        LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
        STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
        WaitForSingleObject,
    },
};

#[derive(Debug, Clone)]
pub(crate) struct Child(Arc<OwnedHandle>);

impl Child {
    pub(crate) fn wait(&mut self) -> io::Result<()> {
        // SAFETY: an independent Arc holds the handle even if the UI closes.
        if unsafe { WaitForSingleObject(self.0.as_raw_handle(), INFINITE) } == WAIT_OBJECT_0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

impl ChildKiller for Child {
    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(self.clone())
    }

    fn kill(&mut self) -> io::Result<()> {
        // SAFETY: target the exact process created here, never a recycled PID.
        unsafe {
            if TerminateProcess(self.0.as_raw_handle(), 1) != 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if WaitForSingleObject(self.0.as_raw_handle(), 0) == WAIT_OBJECT_0 {
                Ok(())
            } else {
                Err(err)
            }
        }
    }
}

// usize backing gives the OS attribute list pointer alignment. Its address
// stays stable when the Vec moves, and Delete runs before the allocation drops.
struct Attributes(Vec<usize>);

impl Attributes {
    fn ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    fn new(console: HPCON) -> io::Result<Self> {
        let mut bytes = 0;
        // SAFETY: first call only queries size. The resulting writable,
        // pointer-aligned buffer outlives both Update and CreateProcess.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
            if bytes == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut list = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            if InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), 1, 0, &mut bytes) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut attrs = Self(list);
            // The PSEUDOCONSOLE attribute takes the HPCON value itself.
            if UpdateProcThreadAttribute(
                attrs.ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console as *const _,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(attrs)
        }
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: constructed only after successful initialization.
        unsafe { DeleteProcThreadAttributeList(self.ptr()) }
    }
}

fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut units: Vec<_> = value.encode_wide().collect();
    if units.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "embedded NUL"));
    }
    units.push(0);
    Ok(units)
}

fn executable(program: &str, path_env: &OsStr) -> io::Result<PathBuf> {
    let mut path = PathBuf::from(program);
    if program.is_empty() || program.contains(['\0', '"']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid program",
        ));
    }
    if path.extension().is_none() {
        path.set_extension("exe");
    }
    if path.is_absolute() {
        return Ok(path);
    }
    // A relative executable name must never cause Windows to try the opened
    // project folder before PATH. The app supplies absolute shell/SSH paths.
    if path.components().count() == 1 && path.file_name().is_some() {
        for dir in env::split_paths(path_env) {
            if dir.is_absolute() {
                let candidate = dir.join(&path);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "program not found"))
}

fn command_line(program: &str, args: &[String]) -> io::Result<Vec<u16>> {
    // Windows argv quoting: a literal quote doubles preceding backslashes
    // plus one escape. Double trailing slashes only inside quotes.
    let mut line = format!("\"{program}\"");
    for arg in args {
        line.push(' ');
        if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
            line.push_str(arg);
            continue;
        }
        line.push('"');
        let mut slashes = 0;
        for c in arg.chars() {
            if c == '\\' {
                slashes += 1;
                continue;
            }
            let count = if c == '"' { slashes * 2 + 1 } else { slashes };
            line.extend(std::iter::repeat_n('\\', count));
            slashes = 0;
            line.push(c);
        }
        line.extend(std::iter::repeat_n('\\', slashes * 2));
        line.push('"');
    }
    wide(OsStr::new(&line))
}

fn environment(command: &portable_pty::CommandBuilder) -> Vec<u16> {
    // Keep the previous per-launch registry refresh (e.g. a newly installed
    // SDK) while preserving inherited non-Unicode Windows environment entries.
    let mut pairs: Vec<_> = command
        .iter_full_env_as_str()
        .map(|(k, v)| (std::ffi::OsString::from(k), std::ffi::OsString::from(v)))
        .collect();
    pairs.extend(env::vars_os().filter(|(k, v)| {
        k.to_str().is_none()
            || (v.to_str().is_none() && command.get_env(k).is_some_and(|current| current == v))
    }));
    pairs.sort_by_cached_key(|(k, _)| k.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (key, value) in pairs {
        block.extend(key.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

pub(super) fn spawn(
    console: HPCON,
    program: &str,
    args: &[String],
    cwd: &Path,
    term: &str,
) -> io::Result<Child> {
    // cmd.exe can interpret the "/c" in "System32/cmd.exe" as a switch
    // even in argv[0]. Normalize only the program, never user arguments.
    let program = program.replace('/', "\\");
    let program = program.as_str();
    let mut command = portable_pty::CommandBuilder::new(program);
    command.env("TERM", term);
    if term == crate::Terminal::DEFAULT_TERM {
        command.env("COLORTERM", "truecolor");
    } else {
        command.env_remove("COLORTERM");
    }
    let app = wide(executable(program, command.get_env("PATH").unwrap_or_default())?.as_os_str())?;
    let mut line = command_line(program, args)?;
    let dir = wide(std::path::absolute(cwd)?.as_os_str())?;
    let block = environment(&command);
    let mut attrs = Attributes::new(console)?;
    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
    si.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
    si.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
    si.lpAttributeList = attrs.ptr();
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: all strings are NUL-terminated and line is writable. No handle
    // inheritance. The process is attached through its pseudoconsole attribute.
    unsafe {
        if CreateProcessW(
            app.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            block.as_ptr().cast(),
            dir.as_ptr(),
            &si.StartupInfo,
            &mut pi,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        drop(OwnedHandle::from_raw_handle(pi.hThread));
        Ok(Child(Arc::new(OwnedHandle::from_raw_handle(pi.hProcess))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_ssh_arguments_and_rejects_truncation() {
        let argv = [
            "-o",
            "HostName=host",
            "",
            "cd /a && echo \"x\"",
            "a b\\",
            "中文",
        ]
        .map(String::from);
        let line = command_line("ssh.exe", &argv).unwrap();
        assert_eq!(
            String::from_utf16(&line[..line.len() - 1]).unwrap(),
            r#""ssh.exe" -o HostName=host "" "cd /a && echo \"x\"" "a b\\" 中文"#
        );
        assert!(command_line("ssh.exe", &["x\0y".into()]).is_err());
        assert!(executable("ab\0cd", OsStr::new("")).is_err());
        assert!(executable(r".\not-in-path.exe", OsStr::new("")).is_err());
    }
}
