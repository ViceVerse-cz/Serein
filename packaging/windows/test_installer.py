"""Offline NSIS install/upgrade/uninstall check. Run only in a disposable Windows user."""
import ctypes
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
import uuid
if os.name == "nt":
    import winreg


class GUID(ctypes.Structure):
    _fields_ = [("bytes", ctypes.c_ubyte * 16)]

    def __init__(self, value):
        super().__init__((ctypes.c_ubyte * 16).from_buffer_copy(uuid.UUID(value).bytes_le))


# Invoke native COM without pywin32 or compiling C# during the test.
def method(pointer, index, result, *arguments):
    table = ctypes.cast(pointer, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
    return ctypes.WINFUNCTYPE(result, ctypes.c_void_p, *arguments)(table[index])


def check_shortcut(shortcut, executable):
    ole = ctypes.OleDLL("ole32")
    shell = ctypes.OleDLL("shell32")
    ole.CoInitializeEx(None, 2)
    link, persist, store = ctypes.c_void_p(), ctypes.c_void_p(), ctypes.c_void_p()
    try:
        ole.CoCreateInstance(ctypes.byref(GUID("00021401-0000-0000-c000-000000000046")), None, 1,
                             ctypes.byref(GUID("000214f9-0000-0000-c000-000000000046")), ctypes.byref(link))
        method(link, 0, ctypes.HRESULT, ctypes.c_void_p, ctypes.c_void_p)(
            link, ctypes.byref(GUID("0000010b-0000-0000-c000-000000000046")), ctypes.byref(persist))
        method(persist, 5, ctypes.HRESULT, ctypes.c_wchar_p, ctypes.c_uint)(persist, str(shortcut), 0)
        target = ctypes.create_unicode_buffer(1024)
        method(link, 3, ctypes.HRESULT, ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p, ctypes.c_uint)(
            link, target, len(target), None, 4)
        assert Path(target.value).samefile(executable), target.value
        working = ctypes.create_unicode_buffer(1024)
        method(link, 8, ctypes.HRESULT, ctypes.c_void_p, ctypes.c_int)(link, working, len(working))
        assert Path(working.value).samefile(executable.parent), working.value
        shell.SHGetPropertyStoreFromParsingName(ctypes.c_wchar_p(str(shortcut)), None, 0,
            ctypes.byref(GUID("886d8eeb-8cf2-4446-8d02-cdba1dbdcf99")), ctypes.byref(store))
        key = GUID("9f4c2855-9f79-4b39-a8d0-e1d42de1d5f3").bytes[:] + list((5).to_bytes(4, "little"))
        key = (ctypes.c_ubyte * 20)(*key)
        value = ctypes.create_string_buffer(24 if ctypes.sizeof(ctypes.c_void_p) == 8 else 16)
        method(store, 5, ctypes.HRESULT, ctypes.c_void_p, ctypes.c_void_p)(store, key, value)
        try:
            assert ctypes.c_ushort.from_buffer(value).value == 31
            app_id = ctypes.c_void_p.from_buffer(value, 8).value
            assert ctypes.wstring_at(app_id) == "cz.viceverse.serein"
        finally:
            ole.PropVariantClear(value)
    finally:
        for pointer in (store, persist, link):
            if pointer:
                method(pointer, 2, ctypes.c_ulong)(pointer)
        ole.CoUninitialize()


def wait_for(predicate):
    for _ in range(100):
        if predicate():
            return
        time.sleep(0.05)
    raise AssertionError("Timed out waiting for fixture/cleanup")


def optional_plugins(repository):
    source = (
        (repository / "packaging" / "windows" / "optional-plugins.nsh")
        .read_text(encoding="utf-8")
    )
    installer = (
        (repository / "packaging" / "windows" / "installer.nsi")
        .read_text(encoding="utf-8")
    )
    assert 'Section /o "${LABEL}" SEC_PLUGIN_${INDEX}' in installer, (
        "Plugin components must be optional"
    )
    assert "!insertmacro MUI_PAGE_COMPONENTS" in installer, "Setup must show component selection"
    records = re.findall(
        r'^!insertmacro OptionalPlugin (\d+) "([^"]+)" "([^"]+)"$',
        source,
        re.MULTILINE,
    )
    assert records, "No optional plugin components are defined"
    assert [int(index) for index, _, _ in records] == list(range(len(records))), (
        "Optional plugin component indexes must be unique and sequential"
    )
    plugins = [(plugin_id, label) for _, plugin_id, label in records]
    ids = [plugin_id for plugin_id, _ in plugins]
    labels = [label for _, label in plugins]
    assert len(ids) == len(set(ids)), "Duplicate optional plugin component"
    assert len(labels) == len(set(labels)), "Duplicate optional plugin label"
    packages = {
        path.name[: -len(".serein-extension")]
        for path in (repository / "extensions" / "plugins" / "packages").glob("*.serein-extension")
    }
    assert set(ids) == packages, {
        "missing setup components": sorted(packages - set(ids)),
        "unknown setup components": sorted(set(ids) - packages),
    }
    return plugins


def validate_components(plugins):
    print(json.dumps({"optional_plugins": len(plugins), "package_list_complete": True}))


def main():
    repository = Path(__file__).resolve().parents[2]
    plugins = optional_plugins(repository)
    if sys.argv[1:] == ["--validate-components"]:
        validate_components(plugins)
        return
    if os.name != "nt":
        raise SystemExit("This behavioral check requires Windows; it never runs the real app.")
    compiler = shutil.which("makensis") or r"C:\Program Files (x86)\NSIS\makensis.exe"
    programs = ctypes.create_unicode_buffer(1024)
    ctypes.OleDLL("shell32").SHGetFolderPathW(None, 2, None, 0, programs)
    shortcut = Path(programs.value) / "Serein.lnk"
    uninstall_key = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Serein"
    assert not shortcut.exists(), "Refusing to overwrite an existing Serein shortcut"
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, uninstall_key):
            raise AssertionError("Refusing to overwrite an existing Serein installation")
    except FileNotFoundError:
        pass
    with tempfile.TemporaryDirectory(prefix="serein-installer-offline-") as temporary:
        root = Path(temporary)
        payload, plugin_payload, output = root / "payload", root / "plugin-payload", root / "output"
        payload.mkdir()
        plugin_payload.mkdir()
        output.mkdir()
        fixture = root / "fixture.rs"
        fixture.write_text('fn main() { if let Some(p) = std::env::args().nth(1) { std::fs::write(p, b"ready").unwrap(); std::thread::sleep(std::time::Duration::from_secs(120)); } }')
        subprocess.run(["rustc", "--edition=2024", "-O", str(fixture), "-o", str(payload / "serein.exe")], check=True)
        (payload / "LICENSE-MIT").write_text("Synthetic installer fixture")
        for name in ("install-notifications.ps1", "setup.ps1"):
            (payload / name).write_text("throw 'Installer must not run or install this optional script'")
        for plugin_id, _ in plugins:
            (plugin_payload / f"{plugin_id}.serein-extension").write_bytes(
                f"synthetic package {plugin_id}".encode()
            )
        subprocess.run([compiler, "-V2", "-NOCD", "-DVERSION=0.0.0-offline", f"-DDIST_DIR={payload}",
                        f"-DOUTPUT_DIR={output}", f"-DOPTIONAL_PLUGIN_DIR={plugin_payload}",
                        str(repository / "packaging" / "windows" / "installer.nsi")],
                       cwd=repository, check=True, timeout=120)
        setup = output / "serein-0.0.0-offline-setup.exe"
        installed = root / "Installed Serein žluťoučký"
        uninstaller = installed / "uninstall.exe"
        copied_uninstaller = root / "uninstall-test.exe"

        def uninstall():
            # NSIS's normal bootstrap detaches a temporary child and returns 0.
            # Run an external copy with _?= to wait for the actual uninstaller.
            shutil.copy2(uninstaller, copied_uninstaller)
            result = subprocess.run(f'"{copied_uninstaller}" /S _?={installed}', timeout=30)
            # Emulation/scanning can briefly retain the exited fixture's image.
            def remove_copy():
                try:
                    copied_uninstaller.unlink()
                    return True
                except PermissionError:
                    return False
            wait_for(remove_copy)
            return result

        timings = []
        running = None
        try:
            # Case-insensitive process recognition, with no GUI, Discord or audio.
            running_exe = root / "SEREIN.EXE"
            shutil.copy2(payload / "serein.exe", running_exe)
            ready = root / "ready"
            running = subprocess.Popen([str(running_exe), str(ready)])
            wait_for(ready.exists)
            # NSIS requires /D= last and unquoted, including paths with spaces.
            result = subprocess.run(f'"{setup}" /S /D={installed}', timeout=30)
            assert result.returncode == 1, result.returncode
            assert not installed.exists()
            running.terminate()
            running.wait(timeout=10)
            running = None
            for _ in range(3):
                start = time.perf_counter()
                subprocess.run(f'"{setup}" /S /D={installed}', check=True, timeout=30)
                timings.append(round((time.perf_counter() - start) * 1000, 3))
                assert (installed / "serein.exe").read_bytes() == (payload / "serein.exe").read_bytes()
                assert uninstaller.is_file()
                assert not (installed / "optional-extensions").exists()
                assert not (installed / "install-notifications.ps1").exists()
                assert not (installed / "setup.ps1").exists()
                check_shortcut(shortcut, installed / "serein.exe")
                with winreg.OpenKey(winreg.HKEY_CURRENT_USER, uninstall_key, 0,
                                    winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
                    assert winreg.QueryValueEx(key, "DisplayVersion")[0] == "0.0.0-offline"
                    assert Path(winreg.QueryValueEx(key, "InstallLocation")[0]).samefile(installed)
                # Exercise removal of files left by an older script-based installer.
                for name in ("install-notifications.ps1", "setup.ps1"):
                    (installed / name).write_text("legacy fixture")
            plugin_id, label = plugins[0]
            subprocess.run(
                f'"{setup}" /S /COMPONENTS="Serein,{label}" /D={installed}',
                check=True,
                timeout=30,
            )
            selected = installed / "optional-extensions" / f"{plugin_id}.serein-extension"
            assert selected.read_bytes() == (plugin_payload / selected.name).read_bytes()
            assert len(list((installed / "optional-extensions").glob("*.serein-extension"))) == 1
            subprocess.run(
                f'"{setup}" /S /COMPONENTS=Serein /D={installed}',
                check=True,
                timeout=30,
            )
            assert not (installed / "optional-extensions").exists()
            ready.unlink()
            running = subprocess.Popen([str(installed / "serein.exe"), str(ready)])
            wait_for(ready.exists)
            result = uninstall()
            assert result.returncode == 1, result.returncode
            assert (installed / "serein.exe").exists() and shortcut.exists()
            running.terminate()
            running.wait(timeout=10)
            running = None
            uninstall().check_returncode()
            wait_for(lambda: not installed.exists())
            assert not shortcut.exists()
            try:
                with winreg.OpenKey(winreg.HKEY_CURRENT_USER, uninstall_key, 0,
                                    winreg.KEY_READ | winreg.KEY_WOW64_64KEY):
                    raise AssertionError("Uninstall registration was not removed")
            except FileNotFoundError:
                pass
            print(json.dumps({"fixture": "synthetic/offline", "architecture": os.environ.get("PROCESSOR_ARCHITECTURE"),
                              "installer_bytes": setup.stat().st_size, "install_ms": timings,
                              "checks": "running guard, Unicode paths, default-unchecked plugins, selected plugin staging, deselection cleanup, shortcut target/working directory/AUMID, upgrade, uninstall"}))
        finally:
            if running is not None:
                running.terminate()
                running.wait(timeout=10)
            if uninstaller.exists():
                uninstall().check_returncode()
                wait_for(lambda: not installed.exists())
            if shortcut.exists():
                shortcut.unlink()


if __name__ == "__main__":
    main()
