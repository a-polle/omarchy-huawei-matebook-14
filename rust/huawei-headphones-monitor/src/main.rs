//! Event-driven 3.5 mm headphone/speaker routing daemon for Huawei MateBook 14 (HKD-WXX).
//!
//! Replaces the Bash loop (`amixer` + `hda-verb` + `timeout` + `alsactl monitor`
//! every 5 s) with direct Linux `HDA_IOCTL_VERB_WRITE` ioctls on `/dev/snd/hwC0D0`
//! and ALSA `snd_ctl` event polling, eliminating all periodic subprocess forks.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::thread::sleep;
use std::time::Duration;

use alsa::ctl::Ctl;
use alsa::mixer::{Mixer, SelemChannelId, SelemId};
use alsa::PollDescriptors;

const POLL_CEILING_MS: libc::c_int = 5000;

// Linux UAPI: _IOWR('H', 0x11, struct hda_verb_ioctl) where size = 8 bytes.
const HDA_IOCTL_VERB_WRITE: libc::c_ulong = 0xC008_4811;

#[repr(C)]
struct HdaVerbIoctl {
    verb: u32,
    res: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JackState {
    Speaker,
    Headphones,
}

fn encode_hda_verb(nid: u32, verb_id: u32, param: u32) -> u32 {
    // The hwdep ioctl takes Linux HDA_VERB fields. The kernel packs the wire command.
    (nid << 24) | (verb_id << 8) | param
}

fn send_verb(hw: &File, nid: u32, verb_id: u32, param: u32) -> io::Result<u32> {
    let mut arg = HdaVerbIoctl {
        verb: encode_hda_verb(nid, verb_id, param),
        res: 0,
    };
    let rc = unsafe { libc::ioctl(hw.as_raw_fd(), HDA_IOCTL_VERB_WRITE as _, &mut arg) };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(arg.res)
    }
}

// WirePlumber selects the active port and sink. Only route the laptop codec here.
fn route(
    state: JackState,
    changed: bool,
    mut write: impl FnMut(u32, u32, u32) -> io::Result<()>,
) -> io::Result<()> {
    // The shared selector needs to be reasserted after a codec power cycle.
    write(0x16, 0x701, u32::from(state == JackState::Speaker))?;
    if !changed {
        return Ok(());
    }
    match state {
        JackState::Speaker => {
            write(0x17, 0x70c, 2)?;
            write(1, 0x715, 2)
        }
        JackState::Headphones => {
            write(0x17, 0x70c, 0)?;
            write(1, 0x717, 2)?;
            write(1, 0x716, 2)?;
            write(1, 0x715, 0)
        }
    }
}

fn parse_card_index(cards_text: &str) -> Option<u32> {
    for line in cards_text.lines() {
        if line.contains("sof-hda-dsp") {
            let trimmed = line.trim_start();
            let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(idx) = digits.parse::<u32>() {
                return Some(idx);
            }
        }
    }
    None
}

fn headphone_state(card_name: &str) -> Option<JackState> {
    let mixer = Mixer::new(card_name, false).ok()?;
    let id = SelemId::new("Headphone", 0);
    let selem = mixer.find_selem(&id)?;
    let sw = selem
        .get_playback_switch(SelemChannelId::FrontLeft)
        .or_else(|_| selem.get_playback_switch(SelemChannelId::mono()))
        .ok()?;
    if sw == 0 {
        Some(JackState::Speaker)
    } else {
        Some(JackState::Headphones)
    }
}

fn wait_ctl_event(ctl: &Ctl, timeout_ms: libc::c_int) {
    let Ok(mut fds) = ctl.get() else {
        sleep(Duration::from_millis(timeout_ms as u64));
        return;
    };
    if fds.is_empty() {
        sleep(Duration::from_millis(timeout_ms as u64));
        return;
    }
    let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) };
    if rc > 0 {
        // Drain all queued ALSA control events before the next iteration.
        while let Ok(Some(_ev)) = ctl.read() {}
    }
}

fn main() {
    sleep(Duration::from_secs(2));

    let cards = match fs::read_to_string("/proc/asound/cards") {
        Ok(c) => c,
        Err(err) => {
            eprintln!("huawei-headphones-monitor: cannot read /proc/asound/cards: {err}");
            std::process::exit(1);
        }
    };
    let Some(card_index) = parse_card_index(&cards) else {
        eprintln!("sof-hda-dsp card is not found in /proc/asound/cards");
        std::process::exit(1);
    };
    let card_name = format!("hw:{card_index}");
    let hwdev = format!("/dev/snd/hwC{card_index}D0");
    let codec = fs::read_to_string(format!("/proc/asound/card{card_index}/codec#0"))
        .expect("cannot identify internal codec");
    if !codec.lines().any(|line| line == "Vendor Id: 0x14f11f86") {
        eprintln!("unsupported codec on {hwdev}, leaving routing unchanged");
        return;
    }

    let ctl = match Ctl::new(&card_name, true) {
        Ok(c) => {
            let _ = c.subscribe_events(true);
            Some(c)
        }
        Err(err) => {
            eprintln!("huawei-headphones-monitor: ctl open failed ({err}), using timer fallback");
            None
        }
    };

    let mut hw_handle: Option<File> = None;
    let mut failed = false;
    let mut old_state: Option<JackState> = None;

    loop {
        if hw_handle.is_none() {
            match OpenOptions::new().read(true).write(true).open(&hwdev) {
                Ok(f) => hw_handle = Some(f),
                Err(err) => {
                    eprintln!("huawei-headphones-monitor: cannot open {hwdev}: {err}");
                    sleep(Duration::from_secs(2));
                    continue;
                }
            }
        }
        let hw = hw_handle.as_ref().unwrap();

        if let Some(state) = headphone_state(&card_name) {
            let changed = old_state != Some(state);
            if let Err(err) = route(state, changed, |nid, verb, value| {
                send_verb(hw, nid, verb, value).map(|_| ())
            }) {
                if !failed {
                    eprintln!("routing {state:?} failed on {hwdev}: {err}");
                }
                failed = true;
                hw_handle = None;
                old_state = None;
                sleep(Duration::from_millis(POLL_CEILING_MS as u64));
                continue;
            }
            failed = false;
            if changed {
                println!("Output routed to {state:?}");
                old_state = Some(state);
            }
        }

        if let Some(ref c) = ctl {
            wait_ctl_event(c, POLL_CEILING_MS);
        } else {
            sleep(Duration::from_millis(POLL_CEILING_MS as u64));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_hwdep_ioctl_words() {
        // Values from Linux include/sound/hda_hwdep.h, HDA_VERB.
        assert_eq!(std::mem::size_of::<HdaVerbIoctl>(), 8);
        assert_eq!(encode_hda_verb(0x01, 0x716, 2), 0x0107_1602);
        assert_eq!(encode_hda_verb(0x16, 0x701, 0x0001), 0x1607_0101);
        assert_eq!(encode_hda_verb(0x16, 0x701, 0x0000), 0x1607_0100);
        assert_eq!(encode_hda_verb(0x17, 0x70C, 0x0002), 0x1707_0C02);
        assert_eq!(encode_hda_verb(0x01, 0x715, 0x0002), 0x0107_1502);
        assert_eq!(encode_hda_verb(0x01, 0x717, 0x0002), 0x0107_1702);
    }

    #[test]
    fn applies_route_once_and_propagates_failures() {
        for (state, expected) in [
            (JackState::Speaker, vec![0x16070101, 0x17070c02, 0x01071502]),
            (
                JackState::Headphones,
                vec![0x16070100, 0x17070c00, 0x01071702, 0x01071602, 0x01071500],
            ),
        ] {
            for changed in [true, false] {
                let mut writes = vec![];
                route(state, changed, |n, v, p| {
                    writes.push(encode_hda_verb(n, v, p));
                    Ok(())
                })
                .unwrap();
                assert_eq!(
                    writes,
                    if changed {
                        &expected[..]
                    } else {
                        &expected[..1]
                    }
                );
            }
            let mut attempts = 0;
            assert!(route(state, true, |_, _, _| {
                attempts += 1;
                Err(io::Error::other("unavailable"))
            })
            .is_err());
            assert_eq!(attempts, 1);
        }
    }

    #[test]
    fn parses_sof_hda_dsp_card_index() {
        let sample = " 0 [sofhdadsp      ]: sof-hda-dsp - sof-hda-dsp\n                      HUAWEI-HKD_WXX-M1010-HKD_WXX_PCB\n";
        assert_eq!(parse_card_index(sample), Some(0));
        let other = " 2 [sofhdadsp      ]: sof-hda-dsp - sof-hda-dsp\n";
        assert_eq!(parse_card_index(other), Some(2));
        assert_eq!(parse_card_index(" 0 [PCH]: HDA-Intel\n"), None);
    }
}
