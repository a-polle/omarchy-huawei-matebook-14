//! Event-driven 3.5 mm headphone/speaker routing daemon for Huawei MateBook 14 (HKD-WXX).
//!
//! Replaces the Bash loop (`amixer` + `hda-verb` + `timeout` + `alsactl monitor`
//! every 5 s) with direct Linux `HDA_IOCTL_VERB_WRITE` ioctls on `/dev/snd/hwC0D0`
//! and ALSA `snd_ctl` event polling, eliminating all periodic subprocess forks.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use alsa::ctl::Ctl;
use alsa::mixer::{Mixer, SelemChannelId, SelemId};
use alsa::PollDescriptors;

const HWDEV: &str = "/dev/snd/hwC0D0";
const SINK: &str =
    "alsa_output.pci-0000_00_1f.3-platform-skl_hda_dsp_generic.HiFi__hw_sofhdadsp__sink";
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
    // 12-bit verb encoding (0x700..0xFFF): nid[27:20] | verb[19:8] | param[7:0]
    ((nid & 0xFF) << 20) | ((verb_id & 0xFFF) << 8) | (param & 0xFF)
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

fn move_output_to_speaker(hw: &File) {
    let _ = send_verb(hw, 0x16, 0x701, 0x0001);
}

fn move_output_to_headphones(hw: &File) {
    let _ = send_verb(hw, 0x16, 0x701, 0x0000);
}

fn find_audio_user() -> Option<(u32, String)> {
    let entries = fs::read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid_str) = name.to_str() else {
            continue;
        };
        if !pid_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(comm) = fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        let comm = comm.trim();
        if comm != "pulseaudio" && comm != "pipewire-pulse" {
            continue;
        }
        let Ok(status) = fs::read_to_string(entry.path().join("status")) else {
            continue;
        };
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(uid) = rest.split_whitespace().next().and_then(|s| s.parse::<u32>().ok()) {
                    if let Some(user) = uid_to_username(uid) {
                        return Some((uid, user));
                    }
                }
            }
        }
    }
    None
}

fn uid_to_username(uid: u32) -> Option<String> {
    let passwd = fs::read_to_string("/etc/passwd").ok()?;
    for line in passwd.lines() {
        let mut parts = line.split(':');
        let user = parts.next()?;
        let _pw = parts.next()?;
        let id = parts.next()?.parse::<u32>().ok()?;
        if id == uid {
            return Some(user.to_string());
        }
    }
    None
}

fn set_pulse_port(port: &str) {
    let Some((uid, user)) = find_audio_user() else {
        return;
    };
    let _ = Command::new("runuser")
        .args([
            "-u",
            &user,
            "--",
            "env",
            &format!("XDG_RUNTIME_DIR=/run/user/{uid}"),
            "pactl",
            "set-sink-port",
            SINK,
            port,
        ])
        .output();
}

fn switch_to_speaker(hw: &File) {
    move_output_to_speaker(hw);
    let _ = send_verb(hw, 0x17, 0x70C, 0x0002); // enable speaker
    let _ = send_verb(hw, 0x01, 0x715, 0x0002); // disable headphones
    set_pulse_port("[Out] Speaker");
}

fn switch_to_headphones(hw: &File) {
    move_output_to_headphones(hw);
    let _ = send_verb(hw, 0x17, 0x70C, 0x0000); // disable speaker
    let _ = send_verb(hw, 0x01, 0x717, 0x0002); // pin output mode
    let _ = send_verb(hw, 0x01, 0x716, 0x0002); // pin enable
    let _ = send_verb(hw, 0x01, 0x715, 0x0000); // clear pin value
    set_pulse_port("[Out] Headphones");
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
    let mut old_state: Option<JackState> = None;

    loop {
        if hw_handle.is_none() {
            match OpenOptions::new().read(true).write(true).open(HWDEV) {
                Ok(f) => hw_handle = Some(f),
                Err(err) => {
                    eprintln!("huawei-headphones-monitor: cannot open {HWDEV}: {err}");
                    sleep(Duration::from_secs(2));
                    continue;
                }
            }
        }
        let hw = hw_handle.as_ref().unwrap();

        if let Some(state) = headphone_state(&card_name) {
            match state {
                JackState::Speaker => move_output_to_speaker(hw),
                JackState::Headphones => move_output_to_headphones(hw),
            }
            if old_state != Some(state) {
                match state {
                    JackState::Speaker => {
                        switch_to_speaker(hw);
                        println!("Headphones disconnected");
                    }
                    JackState::Headphones => {
                        switch_to_headphones(hw);
                        println!("Headphones connected");
                    }
                }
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
    fn encodes_hda_verbs_matching_hda_verb_cli() {
        assert_eq!(encode_hda_verb(0x16, 0x701, 0x0001), 0x0167_0101);
        assert_eq!(encode_hda_verb(0x16, 0x701, 0x0000), 0x0167_0100);
        assert_eq!(encode_hda_verb(0x17, 0x70C, 0x0002), 0x0177_0C02);
        assert_eq!(encode_hda_verb(0x01, 0x715, 0x0002), 0x0017_1502);
        assert_eq!(encode_hda_verb(0x01, 0x717, 0x0002), 0x0017_1702);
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
