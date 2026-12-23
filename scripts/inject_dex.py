from __future__ import annotations

import os
import shutil
import struct
import sys
import zipfile


ATTR_HAS_CODE_RES_ID = 0x0101000C
TYPE_INT_BOOLEAN = 0x12


def _decode_string_pool(buf: bytes, chunk_off: int, chunk_size: int) -> list[str]:
    """Decode Android AXML RES_STRING_POOL_TYPE (0x0001) into a list of strings."""
    if chunk_off + 28 > len(buf):
        return []
    string_count, _style_count, flags, strings_start, _styles_start = struct.unpack_from(
        "<IIIII", buf, chunk_off + 8
    )
    is_utf8 = (flags & (1 << 8)) != 0
    offsets_base = chunk_off + 28
    data_base = chunk_off + strings_start
    chunk_end = chunk_off + chunk_size

    out: list[str] = []
    for i in range(string_count):
        off_pos = offsets_base + i * 4
        if off_pos + 4 > chunk_end:
            out.append("")
            continue
        rel_off = struct.unpack_from("<I", buf, off_pos)[0]
        p = data_base + rel_off
        if p >= chunk_end:
            out.append("")
            continue
        if is_utf8:
            if p >= chunk_end:
                out.append("")
                continue
            b0 = buf[p]
            p += 1
            if b0 & 0x80:
                p += 1
            if p >= chunk_end:
                out.append("")
                continue
            b0 = buf[p]
            p += 1
            if b0 & 0x80:
                if p >= chunk_end:
                    out.append("")
                    continue
                byte_len = ((b0 & 0x7F) << 8) | buf[p]
                p += 1
            else:
                byte_len = b0
            raw = buf[p : min(p + byte_len, chunk_end)]
            out.append(raw.decode("utf-8", errors="replace"))
        else:
            if p + 2 > chunk_end:
                out.append("")
                continue
            u0 = struct.unpack_from("<H", buf, p)[0]
            p += 2
            if u0 & 0x8000:
                if p + 2 > chunk_end:
                    out.append("")
                    continue
                u1 = struct.unpack_from("<H", buf, p)[0]
                p += 2
                char_len = ((u0 & 0x7FFF) << 16) | u1
            else:
                char_len = u0
            raw = buf[p : min(p + char_len * 2, chunk_end)]
            out.append(raw.decode("utf-16-le", errors="replace"))
    return out


def patch_manifest_has_code(manifest_bytes: bytes) -> tuple[bytes, str]:
    """
    If binary AndroidManifest.xml has <application android:hasCode="false">,
    flip that 4-byte boolean attribute value in-place to true (0xFFFFFFFF) so
    Android's LoadedApk loads classes.dex into the app's PathClassLoader.
    """
    if len(manifest_bytes) < 8:
        return manifest_bytes, "manifest too small"

    file_type, file_hdr_size, file_size = struct.unpack_from("<HHI", manifest_bytes, 0)
    if file_type != 0x0003:  # RES_XML_TYPE
        return manifest_bytes, f"not binary AXML (type=0x{file_type:04x})"

    data = bytearray(manifest_bytes)
    strings: list[str] = []
    res_ids: list[int] = []
    patched = False
    found_has_code = None
    has_service_str = False

    off = file_hdr_size
    limit = min(len(data), file_size)
    while off + 8 <= limit:
        ctype, chdr, csize = struct.unpack_from("<HHI", data, off)
        if csize < 8 or off + csize > limit:
            break

        if ctype == 0x0001:  # RES_STRING_POOL_TYPE
            strings = _decode_string_pool(bytes(data), off, csize)
            has_service_str = any("PulseForegroundService" in s for s in strings)
        elif ctype == 0x0180:  # RES_XML_RESOURCE_MAP_TYPE
            cnt = (csize - chdr) // 4
            res_ids = list(struct.unpack_from(f"<{cnt}I", data, off + chdr))
        elif ctype == 0x0102:  # RES_XML_START_ELEMENT_TYPE
            if off + chdr + 20 <= off + csize:
                _ns_idx, name_idx, attr_start, attr_size, attr_count = struct.unpack_from(
                    "<IIHHH", data, off + chdr
                )
                elem_name = strings[name_idx] if name_idx < len(strings) else ""
                if elem_name == "application" and attr_size >= 20:
                    attrs_base = off + chdr + attr_start
                    for i in range(attr_count):
                        aoff = attrs_base + i * attr_size
                        if aoff + 20 > off + csize:
                            break
                        _a_ns, a_name, _a_raw, _v_size, _v_res0, v_type, v_data = struct.unpack_from(
                            "<IIIHBBI", data, aoff
                        )
                        is_has_code_name = a_name < len(strings) and strings[a_name] == "hasCode"
                        is_has_code_id = a_name < len(res_ids) and res_ids[a_name] == ATTR_HAS_CODE_RES_ID
                        if is_has_code_name or is_has_code_id:
                            found_has_code = (v_type, v_data)
                            if v_type == TYPE_INT_BOOLEAN and v_data == 0:
                                struct.pack_into("<I", data, aoff + 16, 0xFFFFFFFF)
                                patched = True

        off += csize

    info = (
        f"patched_hasCode={patched}, prev_hasCode={found_has_code}, "
        f"manifest_has_PulseForegroundService={has_service_str}"
    )
    return bytes(data), info


def main() -> None:
    if len(sys.argv) < 3:
        sys.exit(0)

    apk_path, dex_path = sys.argv[1], sys.argv[2]
    if not os.path.exists(dex_path):
        print("DEX not found:", dex_path)
        sys.exit(1)

    tmp_apk = apk_path + ".tmp"
    with zipfile.ZipFile(apk_path, "r") as zin, zipfile.ZipFile(
        tmp_apk, "w", zipfile.ZIP_DEFLATED
    ) as zout:
        names = set(zin.namelist())
        if "classes.dex" not in names:
            target_dex = "classes.dex"
        else:
            idx = 2
            while f"classes{idx}.dex" in names:
                idx += 1
            target_dex = f"classes{idx}.dex"

        manifest_info = "AndroidManifest.xml not found"
        for item in zin.infolist():
            if item.filename.startswith("META-INF/"):
                continue
            data = zin.read(item.filename)
            if item.filename == "AndroidManifest.xml":
                data, manifest_info = patch_manifest_has_code(data)
            zi = zipfile.ZipInfo(item.filename, date_time=item.date_time)
            zi.compress_type = item.compress_type
            zi.external_attr = item.external_attr
            zout.writestr(zi, data)

        # Store classes.dex uncompressed so zipalign -f 4 aligns it cleanly for ART
        zout.write(dex_path, target_dex, compress_type=zipfile.ZIP_STORED)

    shutil.move(tmp_apk, apk_path)
    print(f"Injected {target_dex} into {apk_path} ({manifest_info})")


if __name__ == "__main__":
    main()
