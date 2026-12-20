use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const SETTINGS_KEY_FOLDER_DRIVES: &str = "linux_folder_drives";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DriveHint {
    pub device: String,
    pub uuid: Option<String>,
    pub label: Option<String>,
    pub fstype: Option<String>,
    pub mountpoint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnmountedSourceDto {
    pub folder_path: String,
    pub device: String,
    pub label: Option<String>,
    pub uuid: Option<String>,
    pub fstype: Option<String>,
    pub encrypted: bool,
    pub expected_mountpoint: Option<String>,
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    #[derive(Debug, Deserialize)]
    struct LsblkOutput {
        blockdevices: Vec<LsblkDevice>,
    }

    #[derive(Debug, Deserialize, Clone)]
    struct LsblkDevice {
        path: Option<String>,
        name: Option<String>,
        label: Option<String>,
        uuid: Option<String>,
        fstype: Option<String>,
        mountpoint: Option<String>,
        mountpoints: Option<Vec<Option<String>>>,
        #[serde(rename = "type")]
        dev_type: Option<String>,
        #[serde(default)]
        children: Vec<LsblkDevice>,
    }

    impl LsblkDevice {
        fn effective_mountpoint(&self) -> Option<String> {
            if let Some(ref mp) = self.mountpoint {
                let trimmed = mp.trim();
                if !trimmed.is_empty() && trimmed != "[SWAP]" {
                    return Some(trimmed.to_string());
                }
            }
            if let Some(ref mps) = self.mountpoints {
                for mp in mps.iter().flatten() {
                    let trimmed = mp.trim();
                    if !trimmed.is_empty() && trimmed != "[SWAP]" {
                        return Some(trimmed.to_string());
                    }
                }
            }
            None
        }

        fn device_path(&self) -> Option<String> {
            if let Some(ref p) = self.path {
                if !p.trim().is_empty() {
                    return Some(p.clone());
                }
            }
            self.name
                .as_ref()
                .filter(|n| !n.trim().is_empty())
                .map(|n| format!("/dev/{n}"))
        }
    }

    fn flatten_devices(devices: &[LsblkDevice], out: &mut Vec<LsblkDevice>) {
        for dev in devices {
            out.push(dev.clone());
            if !dev.children.is_empty() {
                flatten_devices(&dev.children, out);
            }
        }
    }

    fn list_block_devices() -> Vec<LsblkDevice> {
        let output = Command::new("lsblk")
            .args(["-J", "-o", "PATH,NAME,LABEL,UUID,FSTYPE,MOUNTPOINT,MOUNTPOINTS,TYPE"])
            .output();
        let Ok(output) = output else {
            return Vec::new();
        };
        if !output.status.success() {
            return Vec::new();
        }
        let Ok(parsed) = serde_json::from_slice::<LsblkOutput>(&output.stdout) else {
            return Vec::new();
        };
        let mut flat = Vec::new();
        flatten_devices(&parsed.blockdevices, &mut flat);
        flat
    }

    /// Queries `/etc/fstab` mountpoints mapped to device specs (LABEL=, UUID=, /dev/...).
    fn read_fstab_entries() -> Vec<(String, String)> {
        let Ok(content) = std::fs::read_to_string("/etc/fstab") else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() >= 2 && parts[1].starts_with('/') {
                entries.push((parts[0].to_string(), parts[1].replace("\\040", " ")));
            }
        }
        entries
    }

    /// Extracts `(mount_root, label_or_id)` when `folder_path` lives under a standard Linux mount prefix.
    pub(crate) fn extract_mount_prefix(folder_path: &str) -> Option<(String, String)> {
        let path = folder_path.trim().trim_end_matches('/');
        let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        match parts.as_slice() {
            // /run/media/<user>/<label>/...
            ["run", "media", user, label, ..] => {
                Some((format!("/run/media/{user}/{label}"), (*label).to_string()))
            }
            // /media/<user>/<label>/... or /media/<label>/...
            ["media", second, third, ..] => {
                let current_user = std::env::var("USER").unwrap_or_default();
                if !current_user.is_empty() && *second == current_user {
                    Some((format!("/media/{second}/{third}"), (*third).to_string()))
                } else {
                    Some((format!("/media/{second}"), (*second).to_string()))
                }
            }
            ["media", label] => Some((format!("/media/{label}"), (*label).to_string())),
            // /mnt/<label>/...
            ["mnt", label, ..] => Some((format!("/mnt/{label}"), (*label).to_string())),
            _ => None,
        }
    }

    fn is_luks_fstype(fstype: Option<&str>) -> bool {
        fstype
            .map(|f| f.eq_ignore_ascii_case("crypto_luks"))
            .unwrap_or(false)
    }

    fn is_mountable_partition(dev: &LsblkDevice) -> bool {
        let dev_type = dev.dev_type.as_deref().unwrap_or("");
        if dev_type != "part" && dev_type != "crypt" && dev_type != "disk" {
            return false;
        }
        let Some(fs) = dev.fstype.as_deref().map(str::trim) else {
            return false;
        };
        !fs.is_empty() && !fs.eq_ignore_ascii_case("swap")
    }

    fn is_folder_accessible(folder_path: &str) -> bool {
        let p = Path::new(folder_path);
        p.is_dir() && std::fs::read_dir(p).is_ok()
    }

    fn is_mountpoint_mounted(mount_root: &str) -> bool {
        let p = Path::new(mount_root);
        if !p.exists() {
            return false;
        }
        Command::new("mountpoint")
            .args(["-q", mount_root])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn matches_fstab_spec(spec: &str, dev: &LsblkDevice) -> bool {
        if let Some(uuid) = spec.strip_prefix("UUID=") {
            return dev
                .uuid
                .as_deref()
                .map(|u| u.eq_ignore_ascii_case(uuid.trim()))
                .unwrap_or(false);
        }
        if let Some(label) = spec.strip_prefix("LABEL=") {
            return dev
                .label
                .as_deref()
                .map(|l| l.eq_ignore_ascii_case(label.trim()))
                .unwrap_or(false);
        }
        dev.device_path()
            .map(|p| p == spec)
            .unwrap_or(false)
    }

    pub fn probe_drive_hint(folder_path: &str) -> Option<DriveHint> {
        let output = Command::new("findmnt")
            .args(["-n", "-J", "-o", "SOURCE,UUID,LABEL,FSTYPE,TARGET", "--target", folder_path])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        #[derive(Deserialize)]
        struct FindmntOut {
            filesystems: Vec<FindmntFs>,
        }
        #[derive(Deserialize)]
        struct FindmntFs {
            source: Option<String>,
            uuid: Option<String>,
            label: Option<String>,
            fstype: Option<String>,
            target: Option<String>,
        }
        let parsed: FindmntOut = serde_json::from_slice(&output.stdout).ok()?;
        let fs = parsed.filesystems.into_iter().next()?;
        let target = fs.target?;
        // Only record hints for non-root, non-home dedicated mountpoints.
        if target == "/" || target == "/home" || target == "/boot" || target == "/tmp" {
            return None;
        }
        let device = fs.source?;
        if !device.starts_with("/dev/") {
            return None;
        }
        Some(DriveHint {
            device,
            uuid: fs.uuid,
            label: fs.label,
            fstype: fs.fstype,
            mountpoint: target,
        })
    }

    pub fn detect_unmounted_sources(
        folders: &[String],
        hints: &HashMap<String, DriveHint>,
    ) -> Vec<UnmountedSourceDto> {
        let mut results = Vec::new();
        let missing: Vec<&String> = folders
            .iter()
            .filter(|f| {
                if !is_folder_accessible(f) {
                    return true;
                }
                if let Some(hint) = hints.get(*f) {
                    if !is_mountpoint_mounted(&hint.mountpoint) {
                        return true;
                    }
                }
                if let Some((mp, _)) = extract_mount_prefix(f) {
                    if !is_mountpoint_mounted(&mp) {
                        return true;
                    }
                }
                false
            })
            .collect();

        if missing.is_empty() {
            return results;
        }

        let devices = list_block_devices();
        let fstab = read_fstab_entries();

        for folder in missing {
            let mut matched_dev: Option<&LsblkDevice> = None;
            let mut expected_mp: Option<String> = None;

            // 1. Saved DriveHint (highest confidence: UUID -> device -> label)
            if let Some(hint) = hints.get(folder) {
                expected_mp = Some(hint.mountpoint.clone());
                if let Some(ref uuid) = hint.uuid {
                    matched_dev = devices.iter().find(|d| {
                        is_mountable_partition(d)
                            && d.effective_mountpoint().is_none()
                            && d.uuid
                                .as_deref()
                                .map(|u| u.eq_ignore_ascii_case(uuid))
                                .unwrap_or(false)
                    });
                }
                if matched_dev.is_none() {
                    matched_dev = devices.iter().find(|d| {
                        is_mountable_partition(d)
                            && d.effective_mountpoint().is_none()
                            && d.device_path().as_deref() == Some(hint.device.as_str())
                    });
                }
                if matched_dev.is_none() {
                    if let Some(ref label) = hint.label {
                        matched_dev = devices.iter().find(|d| {
                            is_mountable_partition(d)
                                && d.effective_mountpoint().is_none()
                                && d.label
                                    .as_deref()
                                    .map(|l| l.eq_ignore_ascii_case(label))
                                    .unwrap_or(false)
                        });
                    }
                }
            }

            // 2. Match /etc/fstab mountpoints
            if matched_dev.is_none() {
                for (spec, mp) in &fstab {
                    if mp == "/" || mp == "/home" || mp == "/boot" {
                        continue;
                    }
                    let folder_under_mp = folder == mp
                        || folder
                            .strip_prefix(mp.trim_end_matches('/'))
                            .map(|rest| rest.starts_with('/'))
                            .unwrap_or(false);
                    if folder_under_mp {
                        if let Some(dev) = devices.iter().find(|d| {
                            is_mountable_partition(d)
                                && d.effective_mountpoint().is_none()
                                && matches_fstab_spec(spec, d)
                        }) {
                            matched_dev = Some(dev);
                            expected_mp = Some(mp.clone());
                            break;
                        }
                    }
                }
            }

            // 3. Match standard Linux mount prefixes (/run/media/<user>/<label>, /media/..., /mnt/...)
            if matched_dev.is_none() {
                if let Some((mp, token)) = extract_mount_prefix(folder) {
                    expected_mp = expected_mp.or(Some(mp));
                    matched_dev = devices.iter().find(|d| {
                        if !is_mountable_partition(d) || d.effective_mountpoint().is_some() {
                            return false;
                        }
                        d.label
                            .as_deref()
                            .map(|l| l.eq_ignore_ascii_case(&token))
                            .unwrap_or(false)
                            || d.uuid
                                .as_deref()
                                .map(|u| u.eq_ignore_ascii_case(&token))
                                .unwrap_or(false)
                            || d.name
                                .as_deref()
                                .map(|n| n.eq_ignore_ascii_case(&token))
                                .unwrap_or(false)
                    });

                    // If there's an unmounted LUKS container and the prefix didn't match its outer label,
                    // still surface it only when a single unmounted encrypted partition exists.
                    if matched_dev.is_none() {
                        let luks_devs: Vec<&LsblkDevice> = devices
                            .iter()
                            .filter(|d| {
                                is_luks_fstype(d.fstype.as_deref())
                                    && d.children.is_empty()
                                    && d.effective_mountpoint().is_none()
                            })
                            .collect();
                        if luks_devs.len() == 1 {
                            matched_dev = Some(luks_devs[0]);
                        }
                    }
                }
            }

            if let Some(dev) = matched_dev {
                if let Some(device_path) = dev.device_path() {
                    let encrypted = is_luks_fstype(dev.fstype.as_deref());
                    results.push(UnmountedSourceDto {
                        folder_path: folder.clone(),
                        device: device_path,
                        label: dev.label.clone(),
                        uuid: dev.uuid.clone(),
                        fstype: dev.fstype.clone(),
                        encrypted,
                        expected_mountpoint: expected_mp,
                    });
                }
            }
        }

        results
    }

    fn current_uid_gid() -> (String, String) {
        let uid = Command::new("id")
            .arg("-u")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or_else(|| "1000".to_string());
        let gid = Command::new("id")
            .arg("-g")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or_else(|| "1000".to_string());
        (uid, gid)
    }

    fn run_with_stdin(program: &str, args: &[&str], stdin_secret: &str) -> Result<String, String> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed to start {program}: {e}"))?;

        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(stdin_secret.as_bytes());
            if !stdin_secret.ends_with('\n') {
                let _ = stdin.write_all(b"\n");
            }
            let _ = stdin.flush();
        }

        let output = child
            .wait_with_output()
            .map_err(|e| format!("Failed waiting for {program}: {e}"))?;

        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let raw = if !stderr.is_empty() { stderr } else { stdout };
            let lower = raw.to_lowercase();
            if lower.contains("incorrect password")
                || lower.contains("sorry, try again")
                || lower.contains("authentication failure")
                || lower.contains("no key available")
            {
                Err("Incorrect password or passphrase.".to_string())
            } else if raw.is_empty() {
                Err(format!("{program} exited with status {}", output.status))
            } else {
                Err(raw)
            }
        }
    }

    fn sanitize_mount_target(
        expected: Option<&str>,
        folder_path: &str,
        label: Option<&str>,
        device: &str,
    ) -> String {
        let candidate = expected
            .map(str::to_string)
            .or_else(|| extract_mount_prefix(folder_path).map(|(mp, _)| mp));
        if let Some(mp) = candidate {
            let cleaned = mp.trim().trim_end_matches('/');
            if (cleaned.starts_with("/run/media/")
                || cleaned.starts_with("/media/")
                || cleaned.starts_with("/mnt/"))
                && !cleaned.contains('\0')
                && !cleaned.contains("..")
            {
                return cleaned.to_string();
            }
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
        let name = label
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.trim().replace('/', "_"))
            .unwrap_or_else(|| {
                Path::new(device)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("drive")
                    .to_string()
            });
        format!("/run/media/{user}/{name}")
    }

    pub fn unlock_and_mount(
        device: &str,
        password: &str,
        folder_path: &str,
        use_system_prompt: bool,
    ) -> Result<String, String> {
        let device = device.trim();
        if !device.starts_with("/dev/")
            || device.contains('\0')
            || device.contains("..")
            || device.chars().any(char::is_whitespace)
        {
            return Err("Invalid block device path.".to_string());
        }

        // Validate the device actually exists in lsblk output.
        let devices = list_block_devices();
        let Some(dev) = devices
            .iter()
            .find(|d| d.device_path().as_deref() == Some(device))
        else {
            return Err(format!("Device '{device}' was not found."));
        };

        if let Some(existing_mp) = dev.effective_mountpoint() {
            return Ok(existing_mp);
        }

        let encrypted = is_luks_fstype(dev.fstype.as_deref());
        let target = sanitize_mount_target(
            extract_mount_prefix(folder_path).as_ref().map(|(mp, _)| mp.as_str()),
            folder_path,
            dev.label.as_deref(),
            device,
        );

        // If user asked for the desktop polkit prompt, delegate directly to udisksctl.
        if use_system_prompt {
            if encrypted {
                let unlock_out = Command::new("udisksctl")
                    .args(["unlock", "-b", device])
                    .output()
                    .map_err(|e| format!("Failed to invoke udisksctl: {e}"))?;
                if !unlock_out.status.success() {
                    let err = String::from_utf8_lossy(&unlock_out.stderr).trim().to_string();
                    return Err(if err.is_empty() {
                        "Failed to unlock encrypted drive.".to_string()
                    } else {
                        err
                    });
                }
                let stdout = String::from_utf8_lossy(&unlock_out.stdout);
                let mapper = stdout
                    .split_whitespace()
                    .find(|tok| tok.starts_with("/dev/"))
                    .map(|tok| tok.trim_end_matches('.'))
                    .unwrap_or(device);
                let mount_out = Command::new("udisksctl")
                    .args(["mount", "-b", mapper])
                    .output()
                    .map_err(|e| format!("Failed to invoke udisksctl mount: {e}"))?;
                if !mount_out.status.success() {
                    let err = String::from_utf8_lossy(&mount_out.stderr).trim().to_string();
                    return Err(if err.is_empty() {
                        "Unlocked drive, but failed to mount it.".to_string()
                    } else {
                        err
                    });
                }
                return Ok(target);
            } else {
                let mount_out = Command::new("udisksctl")
                    .args(["mount", "-b", device])
                    .output()
                    .map_err(|e| format!("Failed to invoke udisksctl: {e}"))?;
                if !mount_out.status.success() {
                    let err = String::from_utf8_lossy(&mount_out.stderr).trim().to_string();
                    return Err(if err.is_empty() {
                        "Failed to mount drive.".to_string()
                    } else {
                        err
                    });
                }
                return Ok(target);
            }
        }

        // Non-encrypted: try passwordless udisksctl first if no password was entered.
        if !encrypted && password.is_empty() {
            if let Ok(out) = Command::new("udisksctl")
                .args(["mount", "-b", device, "--no-user-interaction"])
                .output()
            {
                if out.status.success() {
                    return Ok(String::from_utf8_lossy(&out.stdout).trim().to_string());
                }
            }
            return Err("Password required to mount this drive.".to_string());
        }

        if encrypted {
            if password.is_empty() {
                return Err("Passphrase required to unlock encrypted drive.".to_string());
            }
            let dev_basename = PathBuf::from(device)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("drive")
                .to_string();
            let mapper_name = format!(
                "umimuko_{}",
                dev_basename
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                    .collect::<String>()
            );
            // Pass the LUKS passphrase via stdin directly (never on CLI args or disk).
            run_with_stdin(
                "pkexec",
                &[
                    "/usr/bin/cryptsetup",
                    "open",
                    device,
                    &mapper_name,
                    "--key-file=-",
                ],
                password,
            )?;
            let mapper_dev = format!("/dev/mapper/{mapper_name}");
            let mount_out = Command::new("udisksctl")
                .args(["mount", "-b", &mapper_dev])
                .output()
                .map_err(|e| format!("Unlocked drive, but failed to invoke udisksctl mount: {e}"))?;
            if !mount_out.status.success() {
                let err = String::from_utf8_lossy(&mount_out.stderr).trim().to_string();
                return Err(if err.is_empty() {
                    "Unlocked drive, but failed to mount it.".to_string()
                } else {
                    err
                });
            }
            return Ok(target);
        }

        // Standard unmounted partition with sudo password provided via stdin.
        run_with_stdin("sudo", &["-S", "-p", "", "mkdir", "-p", &target], password)?;

        let fstype_lower = dev.fstype.as_deref().unwrap_or("").to_lowercase();
        let is_windows_fs = matches!(
            fstype_lower.as_str(),
            "ntfs" | "ntfs3" | "vfat" | "fat32" | "exfat"
        );
        if is_windows_fs {
            let (uid, gid) = current_uid_gid();
            let opts = format!("uid={uid},gid={gid}");
            let primary_res = run_with_stdin(
                "sudo",
                &["-S", "-p", "", "mount", "-o", &opts, device, &target],
                password,
            );
            if primary_res.is_err() && fstype_lower == "ntfs" {
                run_with_stdin(
                    "sudo",
                    &[
                        "-S",
                        "-p",
                        "",
                        "mount",
                        "-t",
                        "ntfs3",
                        "-o",
                        &opts,
                        device,
                        &target,
                    ],
                    password,
                )
                .or(primary_res)?;
            } else {
                primary_res?;
            }
        } else {
            run_with_stdin(
                "sudo",
                &["-S", "-p", "", "mount", device, &target],
                password,
            )?;
        }

        Ok(target)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn test_extract_mount_prefix_variants() {
            assert_eq!(
                extract_mount_prefix("/run/media/genie/New Volume/Music"),
                Some((
                    "/run/media/genie/New Volume".to_string(),
                    "New Volume".to_string()
                ))
            );
            assert_eq!(
                extract_mount_prefix("/mnt/archive/FLAC"),
                Some(("/mnt/archive".to_string(), "archive".to_string()))
            );
            assert_eq!(extract_mount_prefix("/home/genie/Music"), None);
        }

        #[test]
        fn test_sanitize_mount_target_blocks_traversal() {
            assert_eq!(
                sanitize_mount_target(
                    Some("/run/media/genie/New Volume"),
                    "/run/media/genie/New Volume/Music",
                    Some("New Volume"),
                    "/dev/sda2"
                ),
                "/run/media/genie/New Volume"
            );
            let bad = sanitize_mount_target(
                Some("/etc/../evil"),
                "/home/genie/Music",
                Some("MyDrive"),
                "/dev/sdb1",
            );
            assert!(bad.starts_with("/run/media/"));
        }

        #[test]
        fn test_unlock_rejects_invalid_device_paths() {
            assert!(unlock_and_mount("sda2", "pw", "/mnt/a", false).is_err());
            assert!(unlock_and_mount("/dev/../etc/passwd", "pw", "/mnt/a", false).is_err());
            assert!(unlock_and_mount("/dev/sda2; rm -rf /", "pw", "/mnt/a", false).is_err());
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::{detect_unmounted_sources, probe_drive_hint, unlock_and_mount};

#[cfg(not(target_os = "linux"))]
pub fn probe_drive_hint(_folder_path: &str) -> Option<DriveHint> {
    None
}

#[cfg(not(target_os = "linux"))]
pub fn detect_unmounted_sources(
    _folders: &[String],
    _hints: &HashMap<String, DriveHint>,
) -> Vec<UnmountedSourceDto> {
    Vec::new()
}

#[cfg(not(target_os = "linux"))]
pub fn unlock_and_mount(
    _device: &str,
    _password: &str,
    _folder_path: &str,
    _use_system_prompt: bool,
) -> Result<String, String> {
    Err("Drive unlocking is only supported on Linux.".to_string())
}
