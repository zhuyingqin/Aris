"""Build-time only: verified native SDK + PP-OCRv6 Tiny, never the optional weights."""
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile

HERE = Path(__file__).resolve().parent
DESKTOP = HERE.parents[1]
OUT = DESKTOP / 'src-tauri/resources/ocr'
CACHE = DESKTOP / 'src-tauri/target/ocr-cache'
VERSION = '5.0.0a18'
SDK = {
    'win32-x64': ('win_amd64', 'c36ba79337727ce2cedbb4dd6127b86b6dce162b2fb89aa2bffcf7e150f00cfa'),
    'darwin-arm64': ('macosx_arm64', '032d80df1ed3782a6e67cd1be7ccd8aa441722a3924bf4c6e411b5b399eac71d'),
    'darwin-x64': ('macosx_x86_64', '13743121298dd4ecd6bc8e1db0cd79315cc121b9f31a42e7c9fa69fd7ebb8a20'),
    'linux-x64': ('linux_x86_64', '1d24f800584640709fbbb5fe905867aa23aaa6e8f874fe44bce2f2e1997fc2f5'),
    'linux-arm64': ('linux_aarch64', 'dd76f826e0e7e9da108eb7e45d7980273bbbc67cf0c97fc7760c95bb81f9ab45'),
}
TINY = {
    'det.onnx': ('onnx/PP-OCRv6/det/PP-OCRv6_det_tiny.onnx', 'f42c0fbd294d95eac1a550e131b277dac97462c8025fa4b6c3cec1b7894bd3d5'),
    'rec.onnx': ('onnx/PP-OCRv6/rec/PP-OCRv6_rec_tiny.onnx', 'e16e242de5937ad92609223f19bc2aff3727ee40b095f996907c24749bad251b'),
    'dict.txt': ('paddle/PP-OCRv6/rec/PP-OCRv6_rec_tiny/ppocrv6_tiny_dict.txt', 'c5cbe34ef40c29c4df07ed012bf96569cb69a2d2a01a07027e9f13cb832bd9cd'),
}


def fetch(url, digest):
    path = CACHE / url.rsplit('/', 1)[1]
    if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == digest:
        return path.read_bytes()
    with urllib.request.urlopen(url, timeout=90) as response:
        data = response.read(16 * 1024 * 1024)
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f'Bad SHA-256: {url}')
    path.write_bytes(data)
    return data


def build(target, root, stage):
    slug, digest = SDK[target]
    windows = target.startswith('win32')
    name = f'RapidOCRLite-SDK-{slug}-{VERSION}'
    archive = name + ('.zip' if windows else '.tar.gz')
    data = fetch(f'https://github.com/RapidAI/RapidOCRLite/releases/download/v{VERSION}/{archive}', digest)
    sdk = root / target
    headers = sdk / 'include/rapidocrlite'
    headers.mkdir(parents=True)
    (sdk / 'lib').mkdir()
    # Only named headers and libraries from the pinned archive; never unpack arbitrary paths.
    with (zipfile.ZipFile(io.BytesIO(data)) if windows else tarfile.open(fileobj=io.BytesIO(data))) as src:
        def copy(part, dest):
            key = name + '/' + part
            dest.write_bytes(src.read(key) if windows else src.extractfile(key).read())
        copy('LICENSE', stage / 'LICENSE-Apache-2.0.txt')
        for header in ('rapidocrlite.h', 'export.h'):
            copy('include/rapidocrlite/' + header, headers / header)
        lib = 'lib/rapidocrlite.lib' if windows else 'lib/librapidocrlite.a'
        copy(lib, sdk / lib)
        if windows:
            copy('bin/rapidocrlite.dll', stage / 'rapidocrlite.dll')
    output = sdk / 'build'
    if windows:
        # Use the installed MSVC even when the host CMake predates this Visual Studio version.
        vswhere = Path(os.environ['ProgramFiles(x86)']) / 'Microsoft Visual Studio/Installer/vswhere.exe'
        vs = subprocess.check_output([vswhere, '-latest', '-products', '*', '-requires',
                                      'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath'], text=True).strip()
        setup = Path(vs) / 'VC/Auxiliary/Build/vcvars64.bat'
        if not setup.is_file():
            raise RuntimeError('The x64 MSVC build tools are required')
        # Use an explicit relative path: cmd.exe skips the current directory when
        # NoDefaultCurrentDirectoryInExePath is set, so the bare name is not found.
        env = subprocess.check_output(['cmd.exe', '/d', '/u', '/c', 'call .\\vcvars64.bat >nul && set'], cwd=setup.parent).decode('utf-16le')
        variables = dict(line.split('=', 1) for line in env.splitlines() if '=' in line and not line.startswith('='))
        exe = sdk / 'somniq-ocr.exe'
        subprocess.run([Path(variables['VCToolsInstallDir']) / 'bin/Hostx64/x64/cl.exe', '/nologo', '/O2', '/MT',
                        '/DRPOCR_SHARED', '/I', sdk / 'include', HERE / 'reader.c', sdk / lib, '/Fe:' + str(exe)],
                       check=True, cwd=sdk, env=variables)
        return exe
    extra = []
    if target.startswith('darwin'):
        arch = 'arm64' if slug.endswith('arm64') else 'x86_64'
        extra = ['-DCMAKE_OSX_ARCHITECTURES=' + arch, '-DCMAKE_OSX_DEPLOYMENT_TARGET=12.0']
    if target.startswith('linux') and (target.endswith('arm64') != (platform.machine() == 'aarch64')):
        raise ValueError('Build the Linux OCR helper on the target architecture')
    subprocess.run(['cmake', '-S', HERE, '-B', output, '-DSDK=' + sdk.as_posix(), '-DCMAKE_BUILD_TYPE=Release', *extra], check=True)
    subprocess.run(['cmake', '--build', output, '--config', 'Release'], check=True)
    return output / 'somniq-ocr'


def main():
    targets = json.loads(subprocess.check_output(['node', '-p', "JSON.stringify(require('./scripts/bundle-targets.cjs').bundleTargets())"], cwd=DESKTOP))
    CACHE.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=CACHE) as tmp:
        root = Path(tmp)
        stage = root / 'ocr'
        stage.mkdir()
        bins = [build(t, root, stage) for t in targets]
        helper = stage / bins[0].name
        if len(bins) == 1:
            shutil.copy2(bins[0], helper)
        else:
            subprocess.run(['lipo', '-create', *bins, '-output', helper], check=True)
        if sys.platform == 'darwin':
            subprocess.run(['codesign', '--force', '--sign', os.environ.get('APPLE_SIGNING_IDENTITY') or '-', helper], check=True)
        for file, (part, digest) in TINY.items():
            (stage / file).write_bytes(fetch('https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/' + part, digest))
        (stage / 'NOTICE.txt').write_text('RapidAI/RapidOCRLite v5.0.0a18 (Apache-2.0)\nPaddlePaddle/PaddleOCR PP-OCRv6 Tiny, RapidAI/RapidOCR v3.10.0 ONNX export (Apache-2.0)\nNo Indra weights included.\n', encoding='utf8')
        # Load the actual weights and SDK before publishing. Never bundle the probe image.
        native = {'arm64': 'darwin-arm64', 'x86_64': 'darwin-x64'}.get(platform.machine())
        if sys.platform != 'darwin' or native in targets:
            probe = stage / 'input.ppm'
            probe.write_bytes(b'P6\n128 64\n255\n' + b'\xff' * (128 * 64 * 3))
            subprocess.run([helper], cwd=stage, check=True, timeout=30)
            probe.unlink()
        OUT.mkdir(parents=True, exist_ok=True)
        executables = {'somniq-ocr', 'somniq-ocr.exe', 'rapidocrlite.dll'}
        unexpected = {f.name for f in OUT.iterdir()} - {f.name for f in stage.iterdir()} - executables
        if unexpected:
            raise RuntimeError(f'Unexpected OCR resources; check before packaging: {sorted(unexpected)}')
        for obsolete in executables:
            if not (stage / obsolete).is_file():
                (OUT / obsolete).unlink(missing_ok=True)
        for item in stage.iterdir():
            # Publish from the destination directory: inherit its Windows ACL rather
            # than the private SDK staging permissions, and avoid partial copies.
            with tempfile.NamedTemporaryFile(dir=OUT, delete=False) as dest:
                pending = Path(dest.name)
            try:
                shutil.copy2(item, pending)
                os.replace(pending, OUT / item.name)
            finally:
                pending.unlink(missing_ok=True)
        print('Bundled OCR bytes:', sum(f.stat().st_size for f in OUT.iterdir()))


if __name__ == '__main__':
    main()
