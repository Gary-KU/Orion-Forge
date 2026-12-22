//! WinMM output. Only the audio worker owns the device and its three packets.
use super::{BLOCK, RATE};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Media::{
        Audio::{
            CALLBACK_EVENT, HWAVEOUT, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR,
            WAVERR_STILLPLAYING, waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset,
            waveOutUnprepareHeader, waveOutWrite,
        },
        MMSYSERR_NOERROR,
    },
    System::{
        RemoteDesktop::{
            WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_UNLOCK, WTSActive,
            WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
        },
        Threading::{CreateEventW, WaitForSingleObject},
    },
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsIconic},
};

pub(super) fn hwnd(window: &gpui::Window) -> isize {
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(w)) => w.hwnd.get(),
        _ => 0,
    }
}

/// An invalid HWND, disconnected desktop or unknown lock state stays silent.
pub(super) fn suspended(hwnd: isize) -> bool {
    let window = hwnd as HWND;
    let mut pid = 0;
    // SAFETY: the handle is never dereferenced here. User32 validates it and
    // writes the owning process id into stack storage.
    if window.is_null()
        || unsafe { GetWindowThreadProcessId(window, &mut pid) } == 0
        || pid != std::process::id()
        || unsafe { IsIconic(window) } != 0
    {
        return true;
    }
    let mut data = null_mut();
    let mut bytes = 0;
    // SAFETY: WTS returns a system allocation on success. Check the size and
    // level before accessing the union, then release it even on unknown data.
    unsafe {
        if WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut data,
            &mut bytes,
        ) == 0
            || data.is_null()
        {
            return true;
        }
        let info = data.cast::<WTSINFOEXW>();
        let active = bytes as usize >= size_of::<WTSINFOEXW>()
            && (*info).Level == 1
            && (*info).Data.WTSInfoExLevel1.SessionState == WTSActive
            && (*info).Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_UNLOCK as i32;
        WTSFreeMemory(data.cast());
        !active
    }
}

const CHANNELS: usize = 2;
const SAMPLES: usize = BLOCK * CHANNELS;
const HEADER_SIZE: u32 = size_of::<WAVEHDR>() as u32;
const WAIT_LIMIT: Duration = Duration::from_millis(1500);

// WAVEHDR is packed in windows-sys. Keep it first and naturally aligned.
#[repr(C, align(8))]
struct Packet {
    header: WAVEHDR,
    samples: [i16; SAMPLES],
}

struct Slot {
    // Owned allocation. WinMM can update the header asynchronously while
    // prepared, so no Rust reference to Packet survives submission.
    packet: *mut Packet,
    prepared: bool,
}

impl Slot {
    fn new() -> Self {
        Self {
            packet: Box::into_raw(Box::new(Packet {
                header: WAVEHDR::default(),
                samples: [0; SAMPLES],
            })),
            prepared: false,
        }
    }
}

pub(super) struct Device {
    out: HWAVEOUT,
    event: HANDLE,
    slots: [Slot; 3],
    next: usize,
}

fn check(action: &str, code: u32) -> Result<(), String> {
    if code == MMSYSERR_NOERROR {
        Ok(())
    } else {
        Err(format!("音频设备{action}失败（WinMM {code}）"))
    }
}

impl Device {
    pub(super) fn open() -> Result<Self, String> {
        let frame_bytes = (CHANNELS * size_of::<i16>()) as u16;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS as u16,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * u32::from(frame_bytes),
            nBlockAlign: frame_bytes,
            wBitsPerSample: i16::BITS as u16,
            cbSize: 0,
        };
        let mut out = null_mut();
        // SAFETY: the unnamed auto-reset event has one waiter, and outlives
        // the device. WinMM reads the format only within waveOutOpen.
        let event = unsafe { CreateEventW(null(), 0, 0, null()) };
        if event.is_null() {
            return Err(format!(
                "无法创建音频事件 · {}",
                std::io::Error::last_os_error()
            ));
        }
        let code = unsafe {
            waveOutOpen(
                &mut out,
                WAVE_MAPPER,
                &format,
                event as usize,
                0,
                CALLBACK_EVENT,
            )
        };
        if let Err(e) = check("打开", code) {
            unsafe { CloseHandle(event) };
            return Err(e);
        }
        Ok(Self {
            out,
            event,
            slots: std::array::from_fn(|_| Slot::new()),
            next: 0,
        })
    }

    fn reclaim(&mut self, index: usize, deadline: Instant) -> Result<(), String> {
        let slot = &mut self.slots[index];
        if !slot.prepared {
            return Ok(());
        }
        loop {
            // The event can signal another buffer or coalesce completions.
            // Unprepare is the ownership check. Never poll dwFlags in Rust.
            // SAFETY: the first field is the original prepared WAVEHDR.
            let code = unsafe { waveOutUnprepareHeader(self.out, slot.packet.cast(), HEADER_SIZE) };
            if code != WAVERR_STILLPLAYING {
                check("回收缓冲区", code)?;
                slot.prepared = false;
                return Ok(());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("等待音频设备超时".into());
            }
            let ms = remaining.as_millis().max(1) as u32;
            // SAFETY: no other thread can close this event while waiting.
            match unsafe { WaitForSingleObject(self.event, ms) } {
                WAIT_OBJECT_0 | WAIT_TIMEOUT => continue,
                _ => {
                    return Err(format!(
                        "等待音频设备失败 · {}",
                        std::io::Error::last_os_error()
                    ));
                }
            }
        }
    }

    pub(super) fn write(&mut self, pcm: &[i16]) -> Result<(), String> {
        if pcm.len() != SAMPLES {
            return Err("音频缓冲区长度无效".into());
        }
        self.reclaim(self.next, Instant::now() + WAIT_LIMIT)?;
        let slot = &mut self.slots[self.next];
        // SAFETY: only a new or successfully unprepared packet reaches here.
        // Both header and PCM stay at the same address through unprepare.
        unsafe {
            let packet = &mut *slot.packet;
            packet.samples.copy_from_slice(pcm);
            packet.header = WAVEHDR {
                lpData: packet.samples.as_mut_ptr().cast(),
                dwBufferLength: size_of_val(pcm) as u32,
                ..WAVEHDR::default()
            };
            check(
                "准备缓冲区",
                waveOutPrepareHeader(self.out, slot.packet.cast(), HEADER_SIZE),
            )?;
            slot.prepared = true;
            check(
                "写入",
                waveOutWrite(self.out, slot.packet.cast(), HEADER_SIZE),
            )?;
        }
        self.next = (self.next + 1) % self.slots.len();
        Ok(())
    }

    pub(super) fn drain(&mut self) -> Result<(), String> {
        let deadline = Instant::now() + WAIT_LIMIT;
        for offset in 0..self.slots.len() {
            self.reclaim((self.next + offset) % self.slots.len(), deadline)?;
        }
        Ok(())
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: normal shutdown has drained all packets. On errors reset
        // outstanding playback before unpreparing. If a driver refuses to
        // release a packet or close its callback, retain just that resource
        // rather than let the driver access freed memory or a recycled handle.
        unsafe {
            if self.slots.iter().any(|s| s.prepared) {
                waveOutReset(self.out);
            }
            for slot in &self.slots {
                if !slot.prepared
                    || waveOutUnprepareHeader(self.out, slot.packet.cast(), HEADER_SIZE)
                        == MMSYSERR_NOERROR
                {
                    drop(Box::from_raw(slot.packet));
                }
            }
            if waveOutClose(self.out) == MMSYSERR_NOERROR {
                CloseHandle(self.event);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_window_pauses_audio() {
        assert!(suspended(0));
    }

    #[test]
    #[ignore = "requires a working Windows default audio output"]
    fn waveout_silent_smoke() {
        let mut device = Device::open().unwrap();
        let silence = [0_i16; SAMPLES];
        assert!(device.write(&silence[1..]).is_err());
        for _ in 0..7 {
            device.write(&silence).unwrap();
        }
        device.drain().unwrap();
        device.write(&silence).unwrap();
        device.drain().unwrap();
    }
}
