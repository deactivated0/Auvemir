"""Optional Authenticode signing for Windows release binaries."""
import base64
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile


class AuthenticodeSigner:
    def __init__(self):
        self.temporary = None
        self.enabled = any(os.environ.get(name) for name in (
            "AUVEMIR_WINDOWS_CERT_BASE64", "AUVEMIR_WINDOWS_CERT_PASSWORD"))
        self.password = os.environ.get("AUVEMIR_WINDOWS_CERT_PASSWORD", "")

    def __enter__(self):
        if not self.enabled:
            return self
        encoded = os.environ.get("AUVEMIR_WINDOWS_CERT_BASE64", "")
        if not encoded or not self.password:
            raise ValueError("Both Windows signing secrets are required")
        try:
            certificate = base64.b64decode(encoded, validate=True)
        except ValueError:
            raise ValueError("Invalid Windows signing certificate") from None
        if not certificate:
            raise ValueError("Empty Windows signing certificate")
        tool = shutil.which("signtool")
        if not tool:
            kits = Path(os.environ.get("ProgramFiles(x86)", "C:/Program Files (x86)")) / "Windows Kits/10/bin"
            architectures = ["arm64", "x64"] if platform.machine().lower() in ("arm64", "aarch64") else ["x64"]
            for arch in architectures:
                candidates = sorted(kits.glob(f"*/{arch}/signtool.exe"), reverse=True)
                if candidates:
                    tool = str(candidates[0])
                    break
        if not tool:
            raise RuntimeError("Windows SDK signtool was not found")
        self.tool = tool
        self.temporary = tempfile.TemporaryDirectory(prefix="auvemir-sign-")
        try:
            self.cert = Path(self.temporary.name) / "certificate.pfx"
            self.cert.write_bytes(certificate)
            self.cert.chmod(0o600)
        except BaseException:
            self.temporary.cleanup()
            raise
        return self

    def sign(self, path):
        if not self.enabled:
            return
        env = {key: value for key, value in os.environ.items()
               if key not in ("AUVEMIR_WINDOWS_CERT_BASE64", "AUVEMIR_WINDOWS_CERT_PASSWORD")}
        command = [self.tool, "sign", "/f", str(self.cert), "/p", self.password,
                   "/fd", "SHA256", "/tr", "https://timestamp.digicert.com", "/td", "SHA256", str(path)]
        # Avoid printing the command or exception arguments containing the password.
        if subprocess.run(command, env=env, check=False).returncode:
            raise RuntimeError("Authenticode signing failed")
        if subprocess.run([self.tool, "verify", "/pa", "/all", str(path)], env=env, check=False).returncode:
            raise RuntimeError("Authenticode verification failed")

    def __exit__(self, *_):
        if self.temporary:
            self.temporary.cleanup()
