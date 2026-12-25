"""使用 Windows 当前用户的 DPAPI 保存翻译密钥。"""

import base64
import ctypes as ct
from ctypes import wintypes as wt


class _Blob(ct.Structure):
    _fields_ = [("size", wt.DWORD), ("data", ct.c_void_p)]


def _convert(data: bytes, protect: bool) -> bytes:
    library = ct.WinDLL("crypt32", use_last_error=True)
    fn = library.CryptProtectData if protect else library.CryptUnprotectData
    fn.argtypes = [ct.POINTER(_Blob), ct.c_void_p, ct.c_void_p, ct.c_void_p,
                   ct.c_void_p, wt.DWORD, ct.POINTER(_Blob)]
    fn.restype = wt.BOOL
    buf = ct.create_string_buffer(data)
    source, target = _Blob(len(data), ct.addressof(buf)), _Blob()
    if not fn(ct.byref(source), None, None, None, None, 1, ct.byref(target)):
        raise ct.WinError(ct.get_last_error())
    try:
        return ct.string_at(target.data, target.size)
    finally:
        ct.memset(target.data, 0, target.size)
        ct.windll.kernel32.LocalFree(ct.c_void_p(target.data))


def encode(value: str) -> str:
    return base64.b64encode(_convert(value.encode("utf-8"), True)).decode("ascii")


def decode(value: str) -> str:
    return _convert(base64.b64decode(value, validate=True), False).decode("utf-8")
