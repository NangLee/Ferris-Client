use anyhow::{Context, Result, bail};
use eframe::egui;
#[cfg(target_os = "linux")]
use std::fs;
use std::sync::mpsc::{self, Receiver};
use std::{path::PathBuf, process::Command};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

pub enum TrayAction {
    Show,
    Drain,
    Quit,
}

pub struct SystemTray {
    _icon: TrayIcon,
    _show: MenuItem,
    _drain: MenuItem,
    _quit: MenuItem,
    events: Receiver<TrayAction>,
}

impl SystemTray {
    pub fn new(context: &egui::Context) -> Result<Self> {
        let menu = Menu::new();
        let show = MenuItem::new("Open Ferris", true, None);
        let drain = MenuItem::new("Finish current renders and pause", true, None);
        let quit = MenuItem::new("Quit Ferris", true, None);
        menu.append_items(&[&show, &drain, &quit])?;
        let icon = TrayIconBuilder::new()
            .with_tooltip("Ferris Client")
            .with_icon(Icon::from_rgba(icon_pixels(32), 32, 32)?)
            .with_menu(Box::new(menu))
            .build()?;
        let (events, receiver) = mpsc::channel();
        let show_id = show.id().clone();
        let drain_id = drain.id().clone();
        let quit_id = quit.id().clone();
        let menu_context = context.clone();
        let menu_events = events.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let action = if event.id == show_id {
                Some(TrayAction::Show)
            } else if event.id == drain_id {
                Some(TrayAction::Drain)
            } else if event.id == quit_id {
                Some(TrayAction::Quit)
            } else {
                None
            };
            if let Some(action) = action {
                #[cfg(target_os = "windows")]
                show_existing_window();
                let _ = menu_events.send(action);
                menu_context.request_repaint();
            }
        }));
        let tray_context = context.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            ) {
                #[cfg(target_os = "windows")]
                show_existing_window();
                let _ = events.send(TrayAction::Show);
                tray_context.request_repaint();
            }
        }));
        Ok(Self {
            _icon: icon,
            _show: show,
            _drain: drain,
            _quit: quit,
            events: receiver,
        })
    }

    pub fn poll(&self) -> Option<TrayAction> {
        self.events.try_recv().ok()
    }
}

#[cfg(target_os = "windows")]
pub fn show_existing_window() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };

    // Restore directly because a hidden Windows window may stop receiving redraws.
    let title: Vec<u16> = "Ferris Client\0".encode_utf16().collect();
    let mut window = std::ptr::null_mut();
    loop {
        window = unsafe {
            FindWindowExW(
                std::ptr::null_mut(),
                window,
                std::ptr::null(),
                title.as_ptr(),
            )
        };
        if window.is_null() {
            return false;
        }
        let mut process_id = 0;
        unsafe { GetWindowThreadProcessId(window, &mut process_id) };
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
        if process.is_null() {
            continue;
        }
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        let found =
            unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) };
        unsafe { CloseHandle(process) };
        if found == 0
            || !std::path::Path::new(&String::from_utf16_lossy(&path[..length as usize]))
                .file_name()
                .is_some_and(|name| {
                    name.to_string_lossy()
                        .eq_ignore_ascii_case("ferris-client.exe")
                })
        {
            continue;
        }
        unsafe {
            ShowWindow(window, SW_RESTORE);
            SetForegroundWindow(window);
        }
        return true;
    }
}

pub fn icon_pixels(size: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let px = x as f32 / size as f32;
            let py = y as f32 / size as f32;
            let left = (px - 0.34).powi(2) + (py - 0.5).powi(2) < 0.27_f32.powi(2);
            let right = (px - 0.67).powi(2) + (py - 0.5).powi(2) < 0.24_f32.powi(2);
            pixels.extend_from_slice(if left {
                &[255, 107, 139, 255]
            } else if right {
                &[110, 208, 255, 255]
            } else {
                &[32, 32, 38, 255]
            });
        }
    }
    pixels
}

pub fn set_autostart(enabled: bool, start_minimized: bool) -> Result<()> {
    let executable = std::env::current_exe()?;
    #[cfg(target_os = "windows")]
    {
        let mut command = Command::new("reg.exe");
        if enabled {
            command
                .args([
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "FerrisClient",
                    "/t",
                    "REG_SZ",
                    "/d",
                ])
                .arg(format!(
                    "\"{}\"{}",
                    executable.display(),
                    if start_minimized { " --minimized" } else { "" }
                ))
                .arg("/f");
        } else {
            command.args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "FerrisClient",
                "/f",
            ]);
        }
        hide_console(&mut command);
        let result = command
            .output()
            .context("Could not update Windows startup settings")?;
        if enabled && !result.status.success() {
            bail!("Windows could not save the startup entry");
        }
    }
    #[cfg(target_os = "linux")]
    {
        let paths = directories::BaseDirs::new().context("No user configuration directory")?;
        let directory = paths.config_dir().join("autostart");
        let destination = directory.join("ferris-client.desktop");
        if enabled {
            fs::create_dir_all(&directory)?;
            let quoted = executable
                .to_string_lossy()
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('`', "\\`")
                .replace('$', "\\$")
                .replace('%', "%%");
            fs::write(
                destination,
                format!(
                    "[Desktop Entry]\nType=Application\nName=Ferris Client\nExec=\"{quoted}\"{}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
                    if start_minimized { " --minimized" } else { "" }
                ),
            )?;
        } else if destination.exists() {
            fs::remove_file(destination)?;
        }
    }
    Ok(())
}

pub fn add_user_path(directory: PathBuf) -> Result<()> {
    let directory = directory
        .canonicalize()
        .context("The runtime directory does not exist")?;
    #[cfg(target_os = "windows")]
    {
        // Encoded arguments avoid interpolating file paths into PowerShell source.
        let path_json = serde_json::to_string(&directory.to_string_lossy())?;
        let path_b64 =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, path_json);
        let script = format!(
            "$p=ConvertFrom-Json ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{path_b64}'))); $current=[Environment]::GetEnvironmentVariable('Path','User'); $entries=@($current -split ';' | Where-Object {{ $_ }}); if ($entries -notcontains $p) {{ [Environment]::SetEnvironmentVariable('Path',(($entries + $p) -join ';'),'User') }}"
        );
        let mut command = Command::new("powershell.exe");
        command.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
        hide_console(&mut command);
        if !command.status()?.success() {
            bail!("Could not update your user PATH");
        }
    }
    #[cfg(target_os = "linux")]
    {
        let paths = directories::BaseDirs::new().context("No user configuration directory")?;
        let shell_path = directory
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('`', "\\`")
            .replace('$', "\\$");
        let config = paths.config_dir().join("environment.d");
        fs::create_dir_all(&config)?;
        fs::write(
            config.join("90-ferris-ffmpeg.conf"),
            format!("PATH=\"{shell_path}:${{PATH}}\"\n"),
        )?;
    }
    Ok(())
}

pub fn hide_console(command: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = command;
}
