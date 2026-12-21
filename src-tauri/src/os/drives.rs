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
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Component, Path, PathBuf};
    use std::process::{Command, ExitStatus, Stdio};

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

    fn is_folder_under_mountpoint(folder: &str, mp: &str) -> bool {
        let mp_trimmed = mp.trim_end_matches('/');
        if mp_trimmed.is_empty() {
            return false;
        }
        folder == mp
            || folder == mp_trimmed
            || folder
                .strip_prefix(mp_trimmed)
                .map(|rest| rest.starts_with('/'))
                .unwrap_or(false)
    }

    fn find_fstab_mountpoint(
        fstab: &[(String, String)],
        dev: &LsblkDevice,
        folder_path: &str,
    ) -> Option<String> {
        for (spec, mp) in fstab {
            if mp == "/" || mp == "/home" || mp == "/boot" || mp == "/tmp" {
                continue;
            }
            if is_folder_under_mountpoint(folder_path, mp) && matches_fstab_spec(spec, dev) {
                return Some(mp.clone());
            }
        }
        None
    }

    fn should_treat_source_missing(accessible: bool, has_hint: bool, hint_mounted: bool) -> bool {
        !accessible || (has_hint && !hint_mounted)
    }

    fn find_existing_crypt_child<'a>(
        dev: &'a LsblkDevice,
        mapper_name: &str,
    ) -> Option<&'a LsblkDevice> {
        let expected_path = format!("/dev/mapper/{mapper_name}");
        dev.children.iter().find(|c| {
            c.dev_type.as_deref() == Some("crypt")
                && (c.device_path().as_deref() == Some(expected_path.as_str())
                    || c.name.as_deref() == Some(mapper_name))
        })
    }

    fn is_executable_file(path: &Path) -> bool {
        std::fs::metadata(path)
            .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
            .unwrap_or(false)
    }

    fn resolve_cryptsetup_path() -> Result<String, String> {
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                if !dir.is_absolute() {
                    continue;
                }
                let candidate = dir.join("cryptsetup");
                if is_executable_file(&candidate) {
                    if let Some(s) = candidate.to_str() {
                        return Ok(s.to_string());
                    }
                }
            }
        }
        const CANDIDATES: &[&str] = &[
            "/usr/bin/cryptsetup",
            "/usr/sbin/cryptsetup",
            "/sbin/cryptsetup",
        ];
        for candidate in CANDIDATES {
            let p = Path::new(candidate);
            if is_executable_file(p) {
                return Ok((*candidate).to_string());
            }
        }
        Err(
            "Could not find 'cryptsetup'. Please install cryptsetup or use the system prompt."
                .to_string(),
        )
    }

    fn close_crypt_mapper(cryptsetup: &str, mapper_name: &str) {
        let _ = Command::new("pkexec")
            .args([cryptsetup, "close", mapper_name])
            .output();
    }

    fn parse_udisksctl_mountpoint(stdout: &str) -> Option<String> {
        for line in stdout.lines() {
            let trimmed = line.trim();
            if let Some((_, rest)) = trimmed.split_once(" at ") {
                let raw_mp = rest.trim();
                let mp = raw_mp.strip_suffix('.').unwrap_or(raw_mp).trim();
                if mp.starts_with('/') && !mp.contains('\0') {
                    return Some(mp.to_string());
                }
            }
        }
        None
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
                let accessible = is_folder_accessible(f);
                let (has_hint, hint_mounted) = match hints.get(*f) {
                    Some(hint) => (true, is_mountpoint_mounted(&hint.mountpoint)),
                    None => (false, true),
                };
                should_treat_source_missing(accessible, has_hint, hint_mounted)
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
                    if mp == "/" || mp == "/home" || mp == "/boot" || mp == "/tmp" {
                        continue;
                    }
                    if is_folder_under_mountpoint(folder, mp) {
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

    fn format_command_error(
        program: &str,
        status: ExitStatus,
        stdout: &[u8],
        stderr: &[u8],
        fallback: &str,
    ) -> String {
        let stderr_s = String::from_utf8_lossy(stderr).trim().to_string();
        let stdout_s = String::from_utf8_lossy(stdout).trim().to_string();
        let raw = if !stderr_s.is_empty() {
            stderr_s
        } else {
            stdout_s
        };
        let lower = raw.to_lowercase();
        if program == "pkexec" {
            if status.code() == Some(126)
                || lower.contains("request dismissed")
                || lower.contains("dismissed")
                || lower.contains("canceled")
                || lower.contains("cancelled")
            {
                return "System authentication prompt was canceled or dismissed.".to_string();
            }
            if status.code() == Some(127) && (raw.is_empty() || lower.contains("not authorized")) {
                return "Not authorized to unlock this drive via polkit.".to_string();
            }
        }
        if program == "udisksctl"
            && (lower.contains("notauthorizeddismissed")
                || lower.contains("authentication dialog was dismissed")
                || lower.contains("request dismissed"))
        {
            return "System authentication prompt was canceled or dismissed.".to_string();
        }
        if lower.contains("incorrect password")
            || lower.contains("sorry, try again")
            || lower.contains("authentication failure")
            || lower.contains("no key available")
        {
            return "Incorrect password or passphrase.".to_string();
        }
        if !raw.is_empty() {
            raw
        } else if !fallback.is_empty() {
            fallback.to_string()
        } else {
            format!("{program} exited with status {status}")
        }
    }

    fn run_with_stdin(
        program: &str,
        args: &[&str],
        stdin_secret: &str,
        append_newline: bool,
    ) -> Result<String, String> {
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
            if append_newline && !stdin_secret.ends_with('\n') {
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
            Err(format_command_error(
                program,
                output.status,
                &output.stdout,
                &output.stderr,
                "",
            ))
        }
    }

    fn is_safe_custom_mountpoint(mp: &str) -> bool {
        let cleaned = mp.trim();
        if !cleaned.starts_with('/')
            || cleaned.contains('\0')
            || cleaned.chars().any(char::is_control)
        {
            return false;
        }
        let normalized = cleaned.trim_end_matches('/');
        if normalized.is_empty() {
            return false;
        }
        if Path::new(normalized)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return false;
        }
        const FORBIDDEN_EXACT: &[&str] = &[
            "/", "/home", "/boot", "/tmp", "/etc", "/usr", "/var", "/bin", "/sbin", "/lib",
            "/lib64", "/dev", "/proc", "/sys", "/run", "/root",
        ];
        if FORBIDDEN_EXACT.contains(&normalized) {
            return false;
        }
        const FORBIDDEN_PREFIXES: &[&str] = &[
            "/boot/", "/etc/", "/usr/", "/bin/", "/sbin/", "/lib/", "/lib64/", "/dev/", "/proc/",
            "/sys/", "/root/",
        ];
        !FORBIDDEN_PREFIXES
            .iter()
            .any(|prefix| normalized.starts_with(prefix))
    }

    fn sanitize_mount_target(
        expected: Option<&str>,
        folder_path: &str,
        label: Option<&str>,
        device: &str,
    ) -> String {
        if let Some(mp) = expected {
            let cleaned = mp.trim().trim_end_matches('/');
            if is_safe_custom_mountpoint(cleaned) {
                return cleaned.to_string();
            }
        }
        if let Some((mp, _)) = extract_mount_prefix(folder_path) {
            let cleaned = mp.trim().trim_end_matches('/');
            if (cleaned.starts_with("/run/media/")
                || cleaned.starts_with("/media/")
                || cleaned.starts_with("/mnt/"))
                && !cleaned.contains('\0')
                && !cleaned.chars().any(char::is_control)
                && !Path::new(cleaned)
                    .components()
                    .any(|c| matches!(c, Component::ParentDir))
            {
                return cleaned.to_string();
            }
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
        let raw_name = label
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.trim().replace('/', "_"))
            .unwrap_or_else(|| {
                Path::new(device)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("drive")
                    .to_string()
            });
        let name = if raw_name.is_empty() || raw_name == "." || raw_name == ".." {
            "drive".to_string()
        } else {
            raw_name
        };
        format!("/run/media/{user}/{name}")
    }

    pub fn unlock_and_mount(
        device: &str,
        password: &str,
        folder_path: &str,
        expected_mountpoint: Option<&str>,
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

        // Validate the device actually exists and is a mountable partition in lsblk output.
        let devices = list_block_devices();
        let Some(dev) = devices
            .iter()
            .find(|d| d.device_path().as_deref() == Some(device))
        else {
            return Err(format!("Device '{device}' was not found."));
        };

        if !is_mountable_partition(dev) {
            return Err(format!("Device '{device}' is not a mountable partition."));
        }

        if let Some(existing_mp) = dev.effective_mountpoint() {
            return Ok(existing_mp);
        }

        let encrypted = is_luks_fstype(dev.fstype.as_deref());
        let fstab = read_fstab_entries();
        let authoritative_mp = expected_mountpoint
            .map(str::to_string)
            .or_else(|| find_fstab_mountpoint(&fstab, dev, folder_path));
        let target = sanitize_mount_target(
            authoritative_mp.as_deref(),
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
                    return Err(format_command_error(
                        "udisksctl",
                        unlock_out.status,
                        &unlock_out.stdout,
                        &unlock_out.stderr,
                        "Failed to unlock encrypted drive.",
                    ));
                }
                let stdout = String::from_utf8_lossy(&unlock_out.stdout);
                let mapper = stdout
                    .split_whitespace()
                    .rfind(|tok| tok.starts_with("/dev/"))
                    .map(|tok| tok.trim_end_matches('.'))
                    .unwrap_or(device);
                let mount_out = Command::new("udisksctl")
                    .args(["mount", "-b", mapper])
                    .output()
                    .map_err(|e| format!("Failed to invoke udisksctl mount: {e}"))?;
                if !mount_out.status.success() {
                    return Err(format_command_error(
                        "udisksctl",
                        mount_out.status,
                        &mount_out.stdout,
                        &mount_out.stderr,
                        "Unlocked drive, but failed to mount it.",
                    ));
                }
                let mount_stdout = String::from_utf8_lossy(&mount_out.stdout);
                return Ok(parse_udisksctl_mountpoint(&mount_stdout).unwrap_or(target));
            } else {
                let mount_out = Command::new("udisksctl")
                    .args(["mount", "-b", device])
                    .output()
                    .map_err(|e| format!("Failed to invoke udisksctl: {e}"))?;
                if !mount_out.status.success() {
                    return Err(format_command_error(
                        "udisksctl",
                        mount_out.status,
                        &mount_out.stdout,
                        &mount_out.stderr,
                        "Failed to mount drive.",
                    ));
                }
                let mount_stdout = String::from_utf8_lossy(&mount_out.stdout);
                return Ok(parse_udisksctl_mountpoint(&mount_stdout).unwrap_or(target));
            }
        }

        // Non-encrypted: try passwordless udisksctl first if no password was entered.
        if !encrypted && password.is_empty() {
            if let Ok(out) = Command::new("udisksctl")
                .args(["mount", "-b", device, "--no-user-interaction"])
                .output()
            {
                if out.status.success() {
                    let mount_stdout = String::from_utf8_lossy(&out.stdout);
                    return Ok(parse_udisksctl_mountpoint(&mount_stdout).unwrap_or(target));
                }
            }
            return Err("Password required to mount this drive.".to_string());
        }

        if encrypted {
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
            let mapper_dev = format!("/dev/mapper/{mapper_name}");

            let existing_child = find_existing_crypt_child(dev, &mapper_name);
            if let Some(child) = existing_child {
                if let Some(existing_mp) = child.effective_mountpoint() {
                    return Ok(existing_mp);
                }
            }

            let (opened_here, cryptsetup_for_cleanup) = if existing_child.is_some() {
                // Reuse the already-unlocked mapper belonging to this device from a prior partial failure.
                (false, None)
            } else {
                if Path::new(&mapper_dev).exists() {
                    return Err(format!(
                        "Device mapper '{mapper_dev}' already exists for another device."
                    ));
                }
                if password.is_empty() {
                    return Err("Passphrase required to unlock encrypted drive.".to_string());
                }
                let cryptsetup = resolve_cryptsetup_path()?;
                // Pass the LUKS passphrase verbatim via stdin (no trailing newline; never on CLI args or disk).
                run_with_stdin(
                    "pkexec",
                    &[&cryptsetup, "open", device, &mapper_name, "--key-file=-"],
                    password,
                    false,
                )?;
                (true, Some(cryptsetup))
            };

            let mount_out = Command::new("udisksctl")
                .args(["mount", "-b", &mapper_dev])
                .output()
                .map_err(|e| {
                    if opened_here {
                        if let Some(ref cs) = cryptsetup_for_cleanup {
                            close_crypt_mapper(cs, &mapper_name);
                        }
                    }
                    format!("Unlocked drive, but failed to invoke udisksctl mount: {e}")
                })?;
            if !mount_out.status.success() {
                if opened_here {
                    if let Some(ref cs) = cryptsetup_for_cleanup {
                        close_crypt_mapper(cs, &mapper_name);
                    }
                }
                return Err(format_command_error(
                    "udisksctl",
                    mount_out.status,
                    &mount_out.stdout,
                    &mount_out.stderr,
                    "Unlocked drive, but failed to mount it.",
                ));
            }
            let mount_stdout = String::from_utf8_lossy(&mount_out.stdout);
            return Ok(parse_udisksctl_mountpoint(&mount_stdout).unwrap_or(target));
        }

        // Standard unmounted partition with sudo password provided via stdin.
        run_with_stdin(
            "sudo",
            &["-S", "-p", "", "mkdir", "-p", &target],
            password,
            true,
        )?;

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
                true,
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
                    true,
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
                true,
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
            assert_eq!(
                sanitize_mount_target(
                    Some("/data/music/"),
                    "/data/music/FLAC",
                    Some("Archive"),
                    "/dev/sdb1"
                ),
                "/data/music"
            );
            let bad = sanitize_mount_target(
                Some("/etc/../evil"),
                "/home/genie/Music",
                Some("MyDrive"),
                "/dev/sdb1",
            );
            assert!(bad.starts_with("/run/media/"));
            for forbidden in ["/", "/home", "/etc/foo", "/dev/shm", "/boot/efi"] {
                let target = sanitize_mount_target(
                    Some(forbidden),
                    "/home/genie/Music",
                    Some(".."),
                    "/dev/sdb1",
                );
                assert!(target.starts_with("/run/media/"));
                assert!(!target.ends_with("/.."));
            }
        }

        #[test]
        fn test_parse_udisksctl_mountpoint_variants() {
            assert_eq!(
                parse_udisksctl_mountpoint("Mounted /dev/sda1 at /run/media/alice/Music.\n"),
                Some("/run/media/alice/Music".to_string())
            );
            assert_eq!(
                parse_udisksctl_mountpoint(
                    "Mounted /dev/mapper/umimuko_sdb1 at /run/media/alice/Live at Wembley.\n"
                ),
                Some("/run/media/alice/Live at Wembley".to_string())
            );
            assert_eq!(
                parse_udisksctl_mountpoint("Mounted /dev/dm-0 (dm-0) at /data/music"),
                Some("/data/music".to_string())
            );
            assert_eq!(
                parse_udisksctl_mountpoint("Mounted /dev/sda1 at /run/media/alice/v1.0.\n"),
                Some("/run/media/alice/v1.0".to_string())
            );
            assert_eq!(parse_udisksctl_mountpoint("Unexpected output"), None);
            assert_eq!(
                parse_udisksctl_mountpoint("Mounted /dev/sda1 at relative/path."),
                None
            );
            assert_eq!(parse_udisksctl_mountpoint(""), None);
        }

        #[test]
        fn test_should_treat_source_missing_logic() {
            assert!(!should_treat_source_missing(true, false, false));
            assert!(should_treat_source_missing(false, false, false));
            assert!(should_treat_source_missing(true, true, false));
            assert!(!should_treat_source_missing(true, true, true));
        }

        #[test]
        fn test_is_folder_under_mountpoint_boundaries() {
            assert!(is_folder_under_mountpoint("/data/music", "/data/music"));
            assert!(is_folder_under_mountpoint("/data/music/", "/data/music"));
            assert!(is_folder_under_mountpoint(
                "/data/music/FLAC",
                "/data/music/"
            ));
            assert!(!is_folder_under_mountpoint("/data/music2", "/data/music"));
        }

        #[test]
        fn test_find_existing_crypt_child_matches_only_owned_mapper() {
            let dev = LsblkDevice {
                path: Some("/dev/sdb1".to_string()),
                name: Some("sdb1".to_string()),
                label: None,
                uuid: None,
                fstype: Some("crypto_LUKS".to_string()),
                mountpoint: None,
                mountpoints: None,
                dev_type: Some("part".to_string()),
                children: vec![LsblkDevice {
                    path: Some("/dev/dm-0".to_string()),
                    name: Some("umimuko_sdb1".to_string()),
                    label: None,
                    uuid: None,
                    fstype: Some("ext4".to_string()),
                    mountpoint: None,
                    mountpoints: None,
                    dev_type: Some("crypt".to_string()),
                    children: Vec::new(),
                }],
            };
            assert!(find_existing_crypt_child(&dev, "umimuko_sdb1").is_some());
            assert!(find_existing_crypt_child(&dev, "umimuko_sdc1").is_none());
        }

        #[test]
        fn test_run_with_stdin_newline_behavior() {
            assert_eq!(
                run_with_stdin("sh", &["-c", "wc -c"], "secret", false).unwrap(),
                "6"
            );
            assert_eq!(
                run_with_stdin("sh", &["-c", "wc -c"], "secret", true).unwrap(),
                "7"
            );
        }

        #[test]
        fn test_unlock_rejects_invalid_device_paths() {
            assert!(unlock_and_mount("sda2", "pw", "/mnt/a", None, false).is_err());
            assert!(unlock_and_mount("/dev/../etc/passwd", "pw", "/mnt/a", None, false).is_err());
            assert!(unlock_and_mount("/dev/sda2; rm -rf /", "pw", "/mnt/a", None, false).is_err());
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
    _expected_mountpoint: Option<&str>,
    _use_system_prompt: bool,
) -> Result<String, String> {
    Err("Drive unlocking is only supported on Linux.".to_string())
}
