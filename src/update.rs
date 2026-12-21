//! Opt-in updates. The release check and the installer download run only when
//! the user asks for them. Nothing else in the app uses the network.
use crate::{i18n::tr, trf};
use anyhow::{ensure, Context, Result};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use std::{fs, os::unix::fs::DirBuilderExt, path::Path, process::Command};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub const PAGE: &str = "https://github.com/LvEunjung/ProUse/releases/latest";
const RELEASES: &str = "https://github.com/LvEunjung/ProUse/releases";
const APP: &str = "ProUse.app";
// This key is public. The matching private key is kept outside the repository
// and is used only by the release signing script.
const UPDATE_PUBLIC_KEY: [u8; 32] = [
    0xb1, 0x0f, 0x36, 0xb6, 0xef, 0x2e, 0x04, 0x23, 0x1e, 0xa1, 0x75, 0x8b, 0x9c, 0xc2, 0x32, 0x65,
    0x39, 0x2b, 0x3a, 0x7e, 0xdd, 0x5a, 0x05, 0xa5, 0x42, 0x9d, 0x0f, 0x55, 0x49, 0x7d, 0xd0, 0x4c,
];

pub struct Release {
    pub version: String,
    /// File name of the installer, when one is published under the usual name.
    pub asset: Option<String>,
}

fn run(command: &mut Command) -> Result<String> {
    let out = command.output()?;
    let said = if out.stderr.is_empty() {
        &out.stdout
    } else {
        &out.stderr
    };
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(said).trim().to_owned()
    );
    Ok(String::from_utf8(out.stdout)?)
}

// shortcut: the system curl avoids an HTTP client dependency, switch to one if the app needs more than these requests.
fn curl() -> Command {
    let mut curl = Command::new("/usr/bin/curl");
    curl.args(["--silent", "--show-error", "--fail", "--location"])
        .args(["--proto", "=https", "--proto-redir", "=https"])
        .args(["--max-time", "10"]);
    curl
}

fn download(version: &str, name: &str) -> String {
    format!("{RELEASES}/download/v{version}/{name}")
}

fn download_to(path: &Path, url: String, max_filesize: &str) -> Result<()> {
    run(curl()
        .args(["--max-time", "600", "--max-filesize", max_filesize])
        .arg("--output")
        .arg(path)
        .arg(url))?;
    Ok(())
}

/// The version in a release page address. The address comes from the network,
/// so anything but a plain dotted number on the expected site is rejected.
fn version(address: &str) -> Option<&str> {
    let (site, tag) = address.split_once("/ProUse/releases/tag/v")?;
    let plain = !tag.is_empty() && tag.split('.').all(|n| n.parse::<u64>().is_ok());
    (site.starts_with("https://github.com/") && plain).then_some(tag)
}

pub fn newer(latest: &str, current: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> { v.split('.').filter_map(|n| n.parse().ok()).collect() };
    parts(latest) > parts(current)
}

pub fn check() -> Result<Release> {
    // The page redirects to the newest tag. Unlike the API it has no anonymous rate limit.
    let page = run(curl().args([
        "--output",
        "/dev/null",
        "--write-out",
        "%{url_effective}",
        PAGE,
    ]))?;
    let version = version(&page)
        .context(tr("没有找到已发布的版本", "No published release found"))?
        .to_owned();
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x86_64"
    };
    // tools/dmg.py names the installer. Releases up to 0.6.1 ship a ZIP.
    let asset = ["dmg", "zip"]
        .into_iter()
        .map(|kind| format!("ProUse-{version}-macOS-{arch}.{kind}"))
        .find(|name| {
            let url = download(&version, name);
            run(curl().args(["--head", "--output", "/dev/null", &url])).is_ok()
        });
    Ok(Release { version, asset })
}

/// The app around the running executable, when it sits where this process
/// could replace it.
fn bundle(exe: &Path) -> Option<&Path> {
    let app = exe.ancestors().nth(3)?;
    // macOS runs a quarantined app from a random read-only path, not from where it lives.
    let moved = exe
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation");
    (exe.parent()?.ends_with("Contents/MacOS") && app.extension()? == "app" && !moved)
        .then_some(app)
}

/// The published checksum of `name` in a SHA256SUMS listing.
fn listed<'a>(sums: &'a str, name: &str) -> Option<&'a str> {
    sums.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let sum = fields.next()?;
        (fields.next()?.trim_start_matches('*') == name).then_some(sum)
    })
}

fn verify_sums_signature(sums: &[u8], signature: &[u8]) -> Result<()> {
    let key = VerifyingKey::from_bytes(&UPDATE_PUBLIC_KEY)
        .context("invalid embedded update verification key")?;
    let signature = Signature::from_slice(signature).context(tr(
        "发布校验文件的签名格式无效",
        "The release checksum signature has an invalid format",
    ))?;
    key.verify(sums, &signature).map_err(|_| {
        anyhow::anyhow!(tr(
            "发布校验文件的签名校验失败",
            "The release checksum signature is invalid",
        ))
    })
}

// When the new app cannot take the place, the old one goes back.
fn swap(app: &Path, fresh: &Path, old: &Path) -> Result<()> {
    fs::rename(app, old)?;
    if let Err(error) = fs::rename(fresh, app) {
        fs::rename(old, app)?;
        return Err(error.into());
    }
    Ok(())
}

/// Unpacks the installer in `work`, checks what it holds, and puts it in place of `app`.
fn place(archive: &Path, version: &str, binary: &str, app: &Path, work: &Path) -> Result<()> {
    let fresh = work.join(APP);
    if archive.extension().is_some_and(|kind| kind == "dmg") {
        let mount = work.join("mount");
        run(Command::new("/usr/bin/hdiutil")
            .args(["attach", "-nobrowse", "-readonly", "-noautoopen"])
            .arg("-mountpoint")
            .arg(&mount)
            .arg(archive))?;
        let copied = run(Command::new("/usr/bin/ditto")
            .arg(mount.join(APP))
            .arg(&fresh));
        let _ = run(Command::new("/usr/bin/hdiutil").arg("detach").arg(&mount));
        copied?;
    } else {
        run(Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(archive)
            .arg(work))?;
    }
    // The ad-hoc bundle signature checks its internal structure. The signed
    // SHA256SUMS checked before unpacking pins the release publisher.
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&fresh))?;
    let held = run(Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
        .arg(fresh.join("Contents/Info.plist")))?;
    // Restarting runs the same path again, so the new app must hold that program.
    ensure!(
        held.trim() == version && fresh.join("Contents/MacOS").join(binary).is_file(),
        tr(
            "安装包内容与发布版本不符",
            "The installer does not hold the released app"
        )
    );
    swap(app, &fresh, &work.join("old.app"))
}

fn fetch(release: &Release, exe: &Path, app: &Path, work: &Path) -> Result<()> {
    let name = release.asset.as_deref().context(tr(
        "这个版本没有可自动安装的安装包",
        "This release has no installer to install automatically",
    ))?;
    let binary = exe
        .file_name()
        .and_then(|name| name.to_str())
        .context("exe")?;
    let archive = work.join(name);
    download_to(&archive, download(&release.version, name), "300000000")?;
    let sums_path = work.join("SHA256SUMS");
    download_to(
        &sums_path,
        download(&release.version, "SHA256SUMS"),
        "1000000",
    )?;
    let signature_path = work.join("SHA256SUMS.sig");
    download_to(
        &signature_path,
        download(&release.version, "SHA256SUMS.sig"),
        "1024",
    )?;
    let sums_bytes = fs::read(&sums_path)?;
    verify_sums_signature(&sums_bytes, &fs::read(signature_path)?).context(tr(
        "发布校验文件未通过内置公钥验证",
        "The release checksum file failed verification with the embedded key",
    ))?;
    let sums = std::str::from_utf8(&sums_bytes).context(tr(
        "发布校验文件不是有效文本",
        "The release checksum file is not valid text",
    ))?;
    ensure!(
        listed(&sums, name) == Some(crate::model::digest(&fs::read(&archive)?).as_str()),
        tr(
            "安装包与发布的校验和不一致",
            "The installer does not match its published checksum"
        )
    );
    place(&archive, &release.version, binary, app, work)
}

/// Downloads the release and puts it in place of the running app. The caller
/// restarts afterwards. Any failure leaves the installed app as it was.
pub fn install(release: &Release) -> Result<()> {
    let exe = std::env::current_exe()?;
    let app = bundle(&exe).context(tr(
        "当前不是从已安装的 ProUse.app 运行",
        "ProUse is not running from an installed ProUse.app",
    ))?;
    // A private folder next to the app is on the same volume, so the swap is two renames.
    let work = app.with_file_name(".ProUse-update");
    let _ = fs::remove_dir_all(&work);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&work)
        .with_context(|| trf!("无法写入 {}", "Cannot write to {}", work.display()))?;
    let result = fetch(release, &exe, app, &work);
    // This also drops the old app after a swap.
    let _ = fs::remove_dir_all(&work);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    // The redirect target is remote input shown in the interface and spliced
    // into a download address: only a dotted number on the release site passes.
    #[test]
    fn version_accepts_only_plain_release_tags() {
        let page = |tail: &str| format!("https://github.com/owner/ProUse/releases/{tail}");
        assert_eq!(version(&page("tag/v0.7.0")), Some("0.7.0"));
        assert_eq!(version(&page("tag/v12")), Some("12"));
        // No release yet: the redirect stops at the list.
        assert_eq!(version(&page("")), None);
        for bad in [
            "tag/v",
            "tag/v1..2",
            "tag/v1.2-rc",
            "tag/v1.2/../x",
            "tag/1.2",
        ] {
            assert_eq!(version(&page(bad)), None, "{bad}");
        }
        assert_eq!(
            version("https://example.com/ProUse/releases/tag/v9.9.9"),
            None
        );
    }

    // Offer an update only for a strictly higher version, compared by number
    // so 0.10 is above 0.9.
    #[test]
    fn newer_compares_numbers_not_text() {
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("0.6.2", "0.6.1"));
        assert!(newer("1.0", "0.9.9"));
        assert!(!newer("0.6.1", "0.6.1"));
        assert!(!newer("0.6.0", "0.6.1"));
    }

    // Only an installed app may be replaced: a development build has no bundle
    // and a translocated one runs from a path that is not its home.
    #[test]
    fn bundle_is_only_an_installed_app() {
        let installed = Path::new("/Applications/ProUse.app/Contents/MacOS/prouse");
        assert_eq!(
            bundle(installed),
            Some(Path::new("/Applications/ProUse.app"))
        );
        for other in [
            "/work/target/debug/prouse",
            "/work/target/release/examples/MacOS/prouse",
            "/private/var/folders/x/AppTranslocation/1/d/ProUse.app/Contents/MacOS/prouse",
        ] {
            assert_eq!(bundle(Path::new(other)), None, "{other}");
        }
    }

    // A file the release does not list must not install: no listed checksum
    // means no match, never a pass.
    #[test]
    fn listed_checksum_is_for_the_exact_file() {
        let sums = "aa11  ProUse-1.0.0-macOS-arm64.zip\nbb22 *ProUse-1.0.0-macOS-arm64.dmg\ncc33  prouse\n";
        assert_eq!(listed(sums, "ProUse-1.0.0-macOS-arm64.zip"), Some("aa11"));
        assert_eq!(listed(sums, "ProUse-1.0.0-macOS-arm64.dmg"), Some("bb22"));
        assert_eq!(listed(sums, "ProUse-1.0.0-macOS-x86_64.dmg"), None);
        assert_eq!(listed("", "prouse"), None);
    }

    #[test]
    fn signed_checksums_require_the_embedded_key() {
        let sums = b"ProUse test SHA256SUMS\n";
        let signature = [
            0x3f, 0x0b, 0xb7, 0x9e, 0x48, 0xc6, 0x85, 0x03, 0xa5, 0x43, 0x70, 0x70, 0xa6, 0xc2,
            0x4b, 0x00, 0x45, 0x25, 0x57, 0x50, 0x43, 0xfd, 0x00, 0x3d, 0xb2, 0x4f, 0xa4, 0x4b,
            0x1d, 0x8e, 0x65, 0x3a, 0xb7, 0x48, 0x92, 0xeb, 0x82, 0x1c, 0x9a, 0x3a, 0x41, 0x21,
            0x25, 0xdb, 0x63, 0xc6, 0x42, 0x7a, 0xa2, 0xaf, 0xa3, 0xbf, 0xba, 0xc7, 0x69, 0xf7,
            0xcc, 0xa5, 0x84, 0x5c, 0xa6, 0x17, 0xbc, 0x0e,
        ];
        assert!(verify_sums_signature(sums, &signature).is_ok());
        assert!(verify_sums_signature(b"tampered\n", &signature).is_err());
        assert!(verify_sums_signature(sums, &signature[..63]).is_err());
    }

    fn plist_version(app: &Path) -> Result<String> {
        let held = run(Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
            .arg(app.join("Contents/Info.plist")))?;
        Ok(held.trim().to_owned())
    }

    // A signed stand-in for the app, inside a folder of its own.
    fn stand_in(root: &Path, version: &str) -> Result<()> {
        let app = root.join(APP);
        fs::create_dir_all(app.join("Contents/MacOS"))?;
        fs::write(
            app.join("Contents/Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>prouse</string><key>CFBundleIdentifier</key><string>test.prouse.update</string><key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"
            ),
        )?;
        fs::copy("/usr/bin/true", app.join("Contents/MacOS/prouse"))?;
        run(Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-"])
            .arg(&app))?;
        Ok(())
    }

    // The real unpack, signature, version and swap steps run on a stand-in.
    // An installer with another version, without the program, or with a
    // broken signature must leave the installed app untouched.
    #[test]
    fn place_installs_a_checked_zip_and_refuses_the_rest() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let (source, app, work) = (
            tmp.path().join("new"),
            tmp.path().join(APP),
            tmp.path().join("work"),
        );
        stand_in(tmp.path(), "1.0.0")?;
        stand_in(&source, "2.0.0")?;
        let pack = |name: &str| -> Result<std::path::PathBuf> {
            let zip = tmp.path().join(name);
            run(Command::new("/usr/bin/ditto")
                .args(["-c", "-k", "--keepParent"])
                .arg(source.join(APP))
                .arg(&zip))?;
            Ok(zip)
        };
        let good = pack("good.zip")?;
        fs::write(
            source.join(APP).join("Contents/MacOS/prouse"),
            "changed after signing",
        )?;
        let tampered = pack("tampered.zip")?;
        for (archive, version, binary) in [
            (&good, "3.0.0", "prouse"),
            (&good, "2.0.0", "other"),
            (&tampered, "2.0.0", "prouse"),
        ] {
            fs::create_dir(&work)?;
            assert!(place(archive, version, binary, &app, &work).is_err());
            assert_eq!(plist_version(&app)?, "1.0.0");
            fs::remove_dir_all(&work)?;
        }
        fs::create_dir(&work)?;
        place(&good, "2.0.0", "prouse", &app, &work)?;
        assert_eq!(plist_version(&app)?, "2.0.0");
        assert_eq!(plist_version(&work.join("old.app"))?, "1.0.0");
        Ok(())
    }

    // Releases after 0.6.1 ship a disk image, so that path must install too.
    #[test]
    #[ignore = "builds and mounts a disk image, about ten seconds"]
    fn place_installs_from_a_disk_image() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let (source, app, work) = (
            tmp.path().join("new"),
            tmp.path().join(APP),
            tmp.path().join("work"),
        );
        stand_in(tmp.path(), "1.0.0")?;
        stand_in(&source, "2.0.0")?;
        let dmg = tmp.path().join("new.dmg");
        run(Command::new("/usr/bin/hdiutil")
            .args(["create", "-quiet", "-format", "UDZO", "-srcfolder"])
            .arg(&source)
            .arg(&dmg))?;
        fs::create_dir(&work)?;
        place(&dmg, "2.0.0", "prouse", &app, &work)?;
        assert_eq!(plist_version(&app)?, "2.0.0");
        // The image must not stay mounted after the copy.
        assert!(!work.join("mount").join(APP).exists());
        Ok(())
    }

    // Losing the installed app is the one failure an update must never cause.
    #[test]
    fn swap_puts_the_old_app_back_when_the_new_one_is_missing() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let (app, old) = (tmp.path().join("app"), tmp.path().join("old"));
        fs::create_dir(&app)?;
        fs::write(app.join("mark"), "old")?;
        assert!(swap(&app, &tmp.path().join("absent"), &old).is_err());
        assert_eq!(fs::read_to_string(app.join("mark"))?, "old");
        assert!(!old.exists());
        Ok(())
    }
}
