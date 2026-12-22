//! Basic, plaintext NVT. We accept remote echo and suppress-go-ahead on both
//! ends. Reject BINARY, NAWS, TERMINAL-TYPE, LINEMODE and all other options.
//! Do not locally echo user input, which may include an unmasked password.
use super::{Input, Screen, Size, Terminal};
use std::{
    io::{self, Read, Write},
    net::{IpAddr, Shutdown, TcpStream, ToSocketAddrs},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc::{RecvTimeoutError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;
const ECHO: u8 = 1;
const SGA: u8 = 3;

#[derive(Default, Clone, Copy)]
enum State {
    #[default]
    Data,
    Command,
    Option(u8),
    Sub,
    SubCommand,
}
#[derive(Default)]
struct Decoder {
    state: State,
    remote_echo: bool,
    remote_sga: bool,
    local_sga: bool,
    cr: bool,
}

impl Decoder {
    fn negotiate(&mut self, verb: u8, opt: u8) -> Option<u8> {
        let receiving = matches!(verb, WILL | WONT);
        let enable = matches!(verb, WILL | DO);
        let negative = if receiving { DONT } else { WONT };
        let positive = if receiving { DO } else { WILL };
        let flag = match (receiving, opt) {
            (true, ECHO) => &mut self.remote_echo,
            (true, SGA) => &mut self.remote_sga,
            (false, SGA) => &mut self.local_sga,
            _ => return enable.then_some(negative),
        };
        if *flag == enable {
            return None;
        }
        *flag = enable;
        Some(if enable { positive } else { negative })
    }

    // Filter data in place. No subnegotiation body is buffered, even if the
    // peer sends a very long or fragmented SB without a terminating IAC SE.
    fn filter(&mut self, buf: &mut [u8], replies: &mut Vec<u8>) -> usize {
        let mut n = 0;
        for i in 0..buf.len() {
            let b = buf[i];
            self.state = match (self.state, b) {
                (State::Data, IAC) => State::Command,
                (State::Command, IAC) | (State::Data, _) => {
                    if !self.cr || b != 0 {
                        buf[n] = b;
                        n += 1;
                    }
                    self.cr = b == b'\r';
                    State::Data
                }
                (State::Command, DO | DONT | WILL | WONT) => State::Option(b),
                (State::Command, SB) => State::Sub,
                (State::Command, _) => State::Data,
                (State::Option(verb), _) => {
                    if let Some(answer) = self.negotiate(verb, b) {
                        replies.extend_from_slice(&[IAC, answer, b]);
                    }
                    State::Data
                }
                (State::Sub, IAC) => State::SubCommand,
                (State::SubCommand, SE) => State::Data,
                (State::Sub | State::SubCommand, _) => State::Sub,
            };
        }
        n
    }
}

struct Reader<'a> {
    exited: &'a std::sync::atomic::AtomicBool,
    socket: &'a TcpStream,
    writer: Arc<Mutex<TcpStream>>,
    decoder: Decoder,
}
impl Read for Reader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut replies = Vec::new();
        loop {
            // Some Windows providers leave a pending recv alive after shutdown.
            if self.exited.load(Ordering::Acquire) {
                return Ok(0);
            }
            let n = match self.socket.read(buf) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    continue;
                }
                result => result?,
            };
            if n == 0 {
                return if matches!(self.decoder.state, State::Data) {
                    Ok(0)
                } else {
                    Err(io::ErrorKind::UnexpectedEof.into())
                };
            }
            let visible = self.decoder.filter(&mut buf[..n], &mut replies);
            if !replies.is_empty() {
                self.writer.lock().unwrap().write_all(&replies)?;
                replies.clear();
            }
            if visible != 0 {
                return Ok(visible);
            }
        }
    }
}

fn encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for (i, &b) in data.iter().enumerate() {
        match b {
            IAC => out.extend_from_slice(&[IAC, IAC]),
            b'\n' if i != 0 && data[i - 1] == b'\r' => {}
            b'\r' | b'\n' => out.extend_from_slice(b"\r\n"),
            _ => out.push(b),
        }
    }
    out
}

fn valid_host(host: &str) -> bool {
    if host.parse::<IpAddr>().is_ok() {
        return true;
    }
    host.len() <= 253
        && host.trim_end_matches('.').len() >= host.len().saturating_sub(1)
        && host
            .strip_suffix('.')
            .unwrap_or(host)
            .split('.')
            .all(|label| {
                (1..=63).contains(&label.len())
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
}

impl Terminal {
    /// Validate exactly the same endpoint for a saved preset and a live
    /// connection. Does not resolve the hostname or open a socket.
    pub fn validate_telnet(host: &str, port: u16) -> Result<(), String> {
        if port == 0 || !valid_host(host) {
            return Err("Telnet 主机或端口无效".into());
        }
        Ok(())
    }
}

fn connect(host: &str, port: u16) -> Result<TcpStream, String> {
    Terminal::validate_telnet(host, port)?;
    let addresses = (host, port)
        .to_socket_addrs()
        .map_err(|_| "Telnet 主机解析失败")?;
    let deadline = Instant::now() + Duration::from_secs(6);
    for addr in addresses {
        let timeout = deadline.saturating_duration_since(Instant::now());
        if timeout.is_zero() {
            break;
        }
        if let Ok(stream) = TcpStream::connect_timeout(&addr, timeout.min(Duration::from_secs(3))) {
            stream
                .set_write_timeout(Some(Duration::from_secs(3)))
                .map_err(|e| e.to_string())?;
            stream.set_nodelay(true).map_err(|e| e.to_string())?;
            return Ok(stream);
        }
    }
    Err("Telnet 连接失败或超时".into())
}

pub(super) fn open(host: &str, port: u16, size: Size) -> Result<Terminal, String> {
    let socket = connect(host, port)?;
    socket
        .set_read_timeout(Some(Duration::from_millis(250)))
        .map_err(|e| e.to_string())?;
    let writer = Arc::new(Mutex::new(socket.try_clone().map_err(|e| e.to_string())?));
    let (sender, rx) = sync_channel(128);
    let pending = Arc::new(AtomicUsize::new(0));
    let input = Input {
        sender,
        pending: pending.clone(),
    };
    let (notify, wakeups) = async_channel::bounded(1);
    let mut screen = Screen::new(size, &input, notify);
    Arc::get_mut(&mut screen).unwrap().socket = Some(socket);
    let terminal = Terminal {
        screen: screen.clone(),
        master: Arc::new(Mutex::new(None)),
        killer: None,
        input,
        wakeups,
        size,
    };

    let incoming = screen.clone();
    let replies = writer.clone();
    thread::Builder::new()
        .name("telnet-read".into())
        .spawn(move || {
            let socket = incoming.socket.as_ref().unwrap();
            incoming.read(
                Reader {
                    socket,
                    writer: replies,
                    exited: &incoming.exited,
                    decoder: Decoder::default(),
                },
                false,
            );
            let _ = socket.shutdown(Shutdown::Both);
        })
        .map_err(|e| e.to_string())?;
    thread::Builder::new()
        .name("telnet-write".into())
        .spawn(move || {
            while !screen.exited.load(Ordering::Acquire) {
                let data = match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(data) => data,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                pending.fetch_sub(data.len(), Ordering::Relaxed);
                let encoded = encode(&data);
                if writer.lock().unwrap().write_all(&encoded).is_err() {
                    screen.write_failed();
                    let _ = screen.socket.as_ref().unwrap().shutdown(Shutdown::Both);
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(terminal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn pure_endpoint_validation_is_shared_with_presets() {
        for host in ["ab-", "board_01", "a..b", &"a".repeat(64)] {
            assert!(Terminal::validate_telnet(host, 23).is_err());
        }
        for host in ["::1", "example.test.", "board-1"] {
            assert!(Terminal::validate_telnet(host, 0).is_err());
            assert!(Terminal::validate_telnet(host, u16::MAX).is_ok());
        }
    }

    #[test]
    fn hosts_and_options() {
        for host in ["", "a..b", "a:23", "[::1]", "a/b", "\ninvalid", "-a", "a.."] {
            assert!(!valid_host(host));
        }
        for host in ["::1", "127.0.0.1", "office-2.test."] {
            assert!(valid_host(host));
        }
        assert!(Terminal::telnet("localhost", 0, 80, 24).is_err());
        let mut d = Decoder::default();
        assert_eq!(d.negotiate(DO, SGA), Some(WILL));
        assert_eq!(d.negotiate(DO, SGA), None);
        assert_eq!(d.negotiate(DONT, SGA), Some(WONT));
        assert_eq!(d.negotiate(DONT, SGA), None);
        assert_eq!(d.negotiate(WILL, ECHO), Some(DO));
        assert_eq!(d.negotiate(WONT, ECHO), Some(DONT));
        assert_eq!(d.negotiate(WONT, ECHO), None);
    }

    #[test]
    fn streaming_boundaries() {
        let raw = [
            b'a', IAC, IAC, IAC, SB, 1, IAC, IAC, SE, b'q', IAC, SE, b'b', IAC, DO, 42, b'\r', 0,
            b'c',
        ];
        for chunk in 1..=raw.len() {
            let mut d = Decoder::default();
            let mut replies = Vec::new();
            let mut visible = Vec::new();
            for part in raw.to_vec().chunks_mut(chunk) {
                let len = d.filter(part, &mut replies);
                visible.extend_from_slice(&part[..len]);
            }
            assert_eq!(visible, b"a\xffb\rc");
            assert_eq!(replies, [IAC, WONT, 42]);
        }
    }

    #[test]
    fn local_socket_negotiates_and_shuts_down() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut term =
            Terminal::telnet("127.0.0.1", listener.local_addr().unwrap().port(), 80, 20).unwrap();
        assert!(term.is_telnet());
        assert!(term.serial_state().is_none());
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        peer.write_all(&[IAC, WILL, ECHO, IAC, DO, SGA, IAC, WILL, 24, IAC, DO, 31])
            .unwrap();
        let mut reply = [0; 12];
        peer.read_exact(&mut reply).unwrap();
        assert_eq!(
            reply,
            [IAC, DO, ECHO, IAC, WILL, SGA, IAC, DONT, 24, IAC, WONT, 31]
        );
        peer.write_all(b"\x1b[32mHELLO\x1b[0m").unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !term.snapshot().lines[0][0].text.contains("HELLO") {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        assert!(term.send(b"abc\xff\r"));
        let mut raw = [0; 7];
        peer.read_exact(&mut raw).unwrap();
        assert_eq!(&raw, b"abc\xff\xff\r\n");
        let wakeups = term.wakeups();
        drop(term);
        assert_eq!(peer.read(&mut raw).unwrap(), 0);
        while !wakeups.is_closed() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
    }
}
