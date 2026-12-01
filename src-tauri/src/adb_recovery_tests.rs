use super::AdbService;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fake(PathBuf);
impl Fake {
    fn new(body: &str) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "adbbar-test-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let file = dir.join("adb");
        fs::write(&file,format!("#!/bin/sh\nset -eu\ncd \"$(dirname \"$0\")\"\nprintf '%s\\n' \"$*\" >>calls\n{body}\n")).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
        Self(dir)
    }
    fn service(&self) -> AdbService {
        AdbService::new(Some(self.0.join("adb").to_string_lossy().into_owned()))
    }
    fn calls(&self) -> String {
        fs::read_to_string(self.0.join("calls")).unwrap()
    }
}
impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn restart_then_enable_waits_for_usb_and_pins_the_target() {
    let f = Fake::new("case \"$*\" in 'kill-server'|'start-server'|'-d wait-for-usb-device'|'-s PHONE tcpip 15555') ;; '-d get-serialno') echo PHONE;; *) exit 9;; esac");
    let svc = f.service();
    let (restart, enable) =
        tokio::join!(biased; svc.restart_server(), svc.enable_tcpip(None, 15555));
    restart.unwrap();
    enable.unwrap();
    assert_eq!(f.calls(),"kill-server\nstart-server\n-d wait-for-usb-device\n-d get-serialno\n-s PHONE tcpip 15555\n");
}

#[tokio::test]
async fn ambiguous_usb_never_receives_tcpip_and_explicit_selection_works() {
    let f = Fake::new("case \"$*\" in '-d wait-for-usb-device') echo 'more than one USB device' >&2; exit 1;; '-s B wait-for-usb-device'|'-s B tcpip 15555') ;; '-s B get-serialno') echo B;; *) exit 9;; esac");
    let svc = f.service();
    assert!(svc
        .enable_tcpip(None, 15555)
        .await
        .unwrap_err()
        .contains("more than one USB device"));
    assert!(!f.calls().contains("tcpip"));
    svc.enable_tcpip(Some("B"), 15555).await.unwrap();
    assert!(f.calls().ends_with("-s B tcpip 15555\n"));
}

#[tokio::test]
async fn connect_retries_refused_only_then_checks_target() {
    let f = Fake::new("case \"$1\" in connect) if test -f ready; then echo \"connected to $2\"; else touch ready; echo 'Connection refused'; fi;; -s) test \"$3\" = wait-for-device;; *) exit 9;; esac");
    f.service().connect("phone:15555").await.unwrap();
    assert_eq!(
        f.calls(),
        "connect phone:15555\nconnect phone:15555\n-s phone:15555 wait-for-device\n"
    );
}

#[tokio::test]
async fn connect_reports_both_exit_conventions_without_forwarding() {
    for body in [
        "echo 'No route to host'",
        "echo 'No route to host' >&2; exit 1",
    ] {
        let f = Fake::new(body);
        assert!(f
            .service()
            .connect("phone:5555")
            .await
            .unwrap_err()
            .contains("No route to host"));
        assert_eq!(f.calls(), "connect phone:5555\n");
    }
}

#[tokio::test]
async fn an_offline_transport_is_not_reported_connected() {
    let f = Fake::new("if test \"$1\" = connect; then echo \"already connected to $2\"; else echo 'device offline' >&2; exit 1; fi");
    assert!(f
        .service()
        .connect("phone:5555")
        .await
        .unwrap_err()
        .contains("device offline"));
}

#[tokio::test]
#[ignore = "requires ADB_ONLINE_TARGET (already connected Wi-Fi IP:port); never disconnects"]
async fn verify_existing_wifi_transport() {
    let target = std::env::var("ADB_ONLINE_TARGET").unwrap();
    let _: std::net::SocketAddr = target.parse().unwrap();
    let svc = AdbService::new(None);
    assert_eq!(
        svc.get_devices()
            .await
            .unwrap()
            .get(&target)
            .map(String::as_str),
        Some("connected")
    );
    svc.connect(&target).await.unwrap();
    assert!(!svc
        .run(&["-s", &target, "shell", "getprop", "ro.product.model"], 5)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
#[ignore = "restarts the shared ADB server; requires one authorized USB phone and its Wi-Fi endpoint"]
async fn recover_usb_phone_over_wifi() {
    let usb = std::env::var("ADB_RECOVERY_USB").unwrap();
    let target = std::env::var("ADB_RECOVERY_TARGET").unwrap();
    let endpoint: std::net::SocketAddr = target.parse().unwrap();
    let svc = AdbService::new(None);
    assert_eq!(svc.run(&["-d", "get-serialno"], 5).await.unwrap(), usb);
    svc.restart_server().await.unwrap();
    svc.enable_tcpip(None, endpoint.port()).await.unwrap();
    println!("{}", svc.connect(&target).await.unwrap());
    let serial = svc.run(&["-s", &target, "shell", "getprop", "ro.serialno"], 5).await.unwrap();
    assert_eq!(serial, usb, "wireless transport must reach the original USB phone");
}

#[tokio::test]
async fn first_connect_loss_recovery_and_user_disconnect() {
    let f = Fake::new(r#"case "$1" in
        devices) echo 'List of devices attached'; if test -f online; then printf 'phone:5555\tdevice\n'; fi;;
        connect) touch online; echo "connected to $2";;
        -s) test "$3" = wait-for-device && test -f online;;
        disconnect) rm -f online;; *) exit 8;; esac"#);
    let svc = f.service();
    let addr = "phone:5555";
    assert!(svc.get_devices().await.unwrap().is_empty());
    svc.connect(addr).await.unwrap();
    let online = svc.get_devices().await.unwrap();
    assert_eq!(online[addr], "connected");
    assert!(!svc.recover(addr, Some(&online[addr])).await);
    fs::remove_file(f.0.join("online")).unwrap(); // transport lost independently of the app
    let lost = svc.get_devices().await.unwrap();
    assert!(svc.recover(addr, lost.get(addr).map(String::as_str)).await);
    assert_eq!(svc.get_devices().await.unwrap()[addr], "connected");
    svc.disconnect(addr).await.unwrap();
    assert!(!svc.recover(addr, None).await);
    assert!(svc.get_devices().await.unwrap().is_empty());
    assert_eq!(f.calls().lines().filter(|l| *l == "connect phone:5555").count(), 2);
}

#[tokio::test]
async fn failed_recovery_backs_off_but_manual_connect_can_retry() {
    let f = Fake::new("echo 'No route to host' >&2; exit 1");
    let svc = f.service();
    svc.remember_saved("phone:5555").await;
    assert!(!svc.recover("phone:5555", Some("unauthorized")).await);
    assert!(svc.recover("phone:5555", Some("offline")).await);
    assert!(!svc.recover("phone:5555", None).await);
    assert!(svc.connect("phone:5555").await.is_err());
    svc.forget("phone:5555").await;
    assert!(!svc.recover("phone:5555", None).await);
    assert_eq!(f.calls().lines().count(), 2);
}
