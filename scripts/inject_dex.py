from __future__ import annotations

import glob
import os
import re
import shutil
import struct
import subprocess
import sys
import zipfile


ANDROID_NS = "http://schemas.android.com/apk/res/android"
SERVICE_CLASS = "com.kernelpulse.PulseForegroundService"

REQUIRED_PERMISSIONS = [
    "android.permission.POST_NOTIFICATIONS",
    "android.permission.FOREGROUND_SERVICE",
    "android.permission.FOREGROUND_SERVICE_DATA_SYNC",
]

# Official AOSP android.R.attr resource IDs (verified dynamically via android.jar when available)
DEFAULT_ATTR_IDS = {
    "name": 0x01010003,
    "hasCode": 0x0101000C,
    "exported": 0x01010010,
    "foregroundServiceType": 0x01010599,
}
DEFAULT_FGS_TYPE_DATA_SYNC = 0x00000001

RES_XML_TYPE = 0x0003
RES_STRING_POOL_TYPE = 0x0001
RES_XML_RESOURCE_MAP_TYPE = 0x0180
RES_XML_START_NAMESPACE_TYPE = 0x0100
RES_XML_END_NAMESPACE_TYPE = 0x0101
RES_XML_START_ELEMENT_TYPE = 0x0102
RES_XML_END_ELEMENT_TYPE = 0x0103
RES_XML_CDATA_TYPE = 0x0104

SORTED_FLAG = 1 << 0
UTF8_FLAG = 1 << 8

TYPE_STRING = 0x03
TYPE_INT_HEX = 0x11
TYPE_INT_BOOLEAN = 0x12
NO_INDEX = 0xFFFFFFFF


def resolve_android_constants() -> tuple[dict[str, int], int]:
    """Read exact android.R$attr & ServiceInfo constants from android.jar if present."""
    attr_ids = dict(DEFAULT_ATTR_IDS)
    fgs_data_sync = DEFAULT_FGS_TYPE_DATA_SYNC

    android_home = os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT")
    if not android_home:
        return attr_ids, fgs_data_sync

    jars = sorted(glob.glob(os.path.join(android_home, "platforms", "android-*", "android.jar")))
    if not jars:
        return attr_ids, fgs_data_sync
    android_jar = jars[-1]

    try:
        out = subprocess.check_output(
            ["javap", "-constants", "-cp", android_jar, "android.R$attr"],
            text=True,
            stderr=subprocess.DEVNULL,
        )
        for key in list(attr_ids.keys()):
            m = re.search(rf"\b{re.escape(key)}\s*=\s*(-?\d+)\s*;", out)
            if m:
                attr_ids[key] = int(m.group(1)) & 0xFFFFFFFF
    except Exception:
        pass

    try:
        out = subprocess.check_output(
            ["javap", "-constants", "-cp", android_jar, "android.content.pm.ServiceInfo"],
            text=True,
            stderr=subprocess.DEVNULL,
        )
        m = re.search(r"\bFOREGROUND_SERVICE_TYPE_DATA_SYNC\s*=\s*(-?\d+)\s*;", out)
        if m:
            fgs_data_sync = int(m.group(1)) & 0xFFFFFFFF
    except Exception:
        pass

    return attr_ids, fgs_data_sync


def _encode_utf8_len(val: int) -> bytes:
    if val < 0x80:
        return bytes([val])
    return bytes([0x80 | ((val >> 8) & 0x7F), val & 0xFF])


def _encode_utf16_len(val: int) -> bytes:
    if val < 0x8000:
        return struct.pack("<H", val)
    return struct.pack("<HH", 0x8000 | ((val >> 16) & 0x7FFF), val & 0xFFFF)


def _decode_string_pool(chunk: bytes) -> tuple[list[str], int, int, bytes]:
    """Decode RES_STRING_POOL_TYPE into (strings, flags, style_count, raw_styles_tail)."""
    _ctype, hdr_size, chunk_size = struct.unpack_from("<HHI", chunk, 0)
    string_count, style_count, flags, strings_start, styles_start = struct.unpack_from(
        "<IIIII", chunk, 8
    )
    is_utf8 = (flags & UTF8_FLAG) != 0
    offsets_base = hdr_size
    data_base = strings_start
    data_end = styles_start if (style_count > 0 and styles_start > 0) else chunk_size

    strings: list[str] = []
    for i in range(string_count):
        rel_off = struct.unpack_from("<I", chunk, offsets_base + i * 4)[0]
        p = data_base + rel_off
        if p >= data_end:
            strings.append("")
            continue
        if is_utf8:
            b0 = chunk[p]
            p += 1
            if b0 & 0x80:
                p += 1
            b0 = chunk[p]
            p += 1
            if b0 & 0x80:
                byte_len = ((b0 & 0x7F) << 8) | chunk[p]
                p += 1
            else:
                byte_len = b0
            strings.append(chunk[p : min(p + byte_len, data_end)].decode("utf-8", errors="replace"))
        else:
            u0 = struct.unpack_from("<H", chunk, p)[0]
            p += 2
            if u0 & 0x8000:
                u1 = struct.unpack_from("<H", chunk, p)[0]
                p += 2
                char_len = ((u0 & 0x7FFF) << 16) | u1
            else:
                char_len = u0
            strings.append(
                chunk[p : min(p + char_len * 2, data_end)].decode("utf-16-le", errors="replace")
            )

    styles_tail = b""
    if style_count > 0 and styles_start > 0:
        style_offsets = chunk[offsets_base + string_count * 4 : offsets_base + (string_count + style_count) * 4]
        style_data = chunk[styles_start:chunk_size]
        styles_tail = style_offsets + style_data

    return strings, flags, style_count, styles_tail


def _encode_string_pool(
    strings: list[str],
    flags: int,
    style_count: int = 0,
    styles_tail: bytes = b"",
    remap_fn=None,
) -> bytes:
    """Encode string list back into a valid 4-byte-aligned RES_STRING_POOL_TYPE chunk."""
    # Clear SORTED_FLAG because we may insert/append new strings.
    out_flags = flags & ~SORTED_FLAG
    is_utf8 = (out_flags & UTF8_FLAG) != 0

    offsets: list[int] = []
    str_blob = bytearray()
    for s in strings:
        offsets.append(len(str_blob))
        if is_utf8:
            utf16_len = len(s.encode("utf-16-le")) // 2
            raw = s.encode("utf-8")
            str_blob.extend(_encode_utf8_len(utf16_len))
            str_blob.extend(_encode_utf8_len(len(raw)))
            str_blob.extend(raw)
            str_blob.append(0)
        else:
            raw = s.encode("utf-16-le")
            utf16_len = len(raw) // 2
            str_blob.extend(_encode_utf16_len(utf16_len))
            str_blob.extend(raw)
            str_blob.extend(b"\x00\x00")

    while len(str_blob) % 4 != 0:
        str_blob.append(0)

    hdr_size = 28
    strings_start = hdr_size + len(strings) * 4 + style_count * 4

    style_offsets_bytes = b""
    style_data_bytes = b""
    styles_start = 0
    if style_count > 0 and styles_tail:
        style_offsets_bytes = styles_tail[: style_count * 4]
        raw_style_data = bytearray(styles_tail[style_count * 4 :])
        if remap_fn is not None:
            pos = 0
            while pos + 4 <= len(raw_style_data):
                val = struct.unpack_from("<I", raw_style_data, pos)[0]
                if val == NO_INDEX:
                    pos += 4
                elif pos + 12 <= len(raw_style_data):
                    struct.pack_into("<I", raw_style_data, pos, remap_fn(val))
                    pos += 12
                else:
                    break
        while len(raw_style_data) % 4 != 0:
            raw_style_data.append(0)
        style_data_bytes = bytes(raw_style_data)
        styles_start = strings_start + len(str_blob)

    total_size = strings_start + len(str_blob) + len(style_data_bytes)
    header = struct.pack(
        "<HHIIIIII",
        RES_STRING_POOL_TYPE,
        hdr_size,
        total_size,
        len(strings),
        style_count,
        out_flags,
        strings_start,
        styles_start,
    )
    offsets_bytes = struct.pack(f"<{len(offsets)}I", *offsets) if offsets else b""
    return header + offsets_bytes + style_offsets_bytes + bytes(str_blob) + style_data_bytes


def _remap_chunk_strings(chunk: bytes, remap_fn) -> bytes:
    """Remap all string pool indices inside an XML node chunk."""
    ctype, chdr, csize = struct.unpack_from("<HHI", chunk, 0)
    buf = bytearray(chunk)

    if ctype in (
        RES_XML_START_NAMESPACE_TYPE,
        RES_XML_END_NAMESPACE_TYPE,
        RES_XML_START_ELEMENT_TYPE,
        RES_XML_END_ELEMENT_TYPE,
        RES_XML_CDATA_TYPE,
    ):
        # ResXMLTree_node.comment at offset 12
        if chdr >= 16:
            comment = struct.unpack_from("<I", buf, 12)[0]
            struct.pack_into("<I", buf, 12, remap_fn(comment))

    if ctype in (RES_XML_START_NAMESPACE_TYPE, RES_XML_END_NAMESPACE_TYPE):
        p, u = struct.unpack_from("<II", buf, chdr)
        struct.pack_into("<II", buf, chdr, remap_fn(p), remap_fn(u))
    elif ctype == RES_XML_END_ELEMENT_TYPE:
        ns, name = struct.unpack_from("<II", buf, chdr)
        struct.pack_into("<II", buf, chdr, remap_fn(ns), remap_fn(name))
    elif ctype == RES_XML_CDATA_TYPE:
        data_idx = struct.unpack_from("<I", buf, chdr)[0]
        struct.pack_into("<I", buf, chdr, remap_fn(data_idx))
        v_type = buf[chdr + 7]
        if v_type == TYPE_STRING:
            v_data = struct.unpack_from("<I", buf, chdr + 8)[0]
            struct.pack_into("<I", buf, chdr + 8, remap_fn(v_data))
    elif ctype == RES_XML_START_ELEMENT_TYPE:
        ns, name, attr_start, attr_size, attr_count = struct.unpack_from("<IIHHH", buf, chdr)
        struct.pack_into("<II", buf, chdr, remap_fn(ns), remap_fn(name))
        attrs_base = chdr + attr_start
        for i in range(attr_count):
            aoff = attrs_base + i * attr_size
            a_ns, a_name, a_raw, _v_size, _v_res0, v_type, v_data = struct.unpack_from(
                "<IIIHBBI", buf, aoff
            )
            new_v_data = remap_fn(v_data) if v_type == TYPE_STRING else v_data
            struct.pack_into(
                "<IIIHBBI",
                buf,
                aoff,
                remap_fn(a_ns),
                remap_fn(a_name),
                remap_fn(a_raw),
                _v_size,
                _v_res0,
                v_type,
                new_v_data,
            )

    return bytes(buf)


def _make_start_element(
    name_idx: int,
    attrs: list[tuple[int, int, int, int, int]],
    line_num: int = 0,
) -> bytes:
    """
    Build a RES_XML_START_ELEMENT_TYPE chunk.
    Each attr tuple is (ns_idx, name_idx, raw_value_idx, data_type, data_val).
    """
    hdr_size = 16
    attr_ext_size = 20
    attr_size = 20
    total_size = hdr_size + attr_ext_size + len(attrs) * attr_size
    node_hdr = struct.pack("<HHIII", RES_XML_START_ELEMENT_TYPE, hdr_size, total_size, line_num, NO_INDEX)
    attr_ext = struct.pack(
        "<IIHHHHHH",
        NO_INDEX,
        name_idx,
        attr_ext_size,
        attr_size,
        len(attrs),
        0,
        0,
        0,
    )
    attr_bytes = bytearray()
    for ns_idx, aname_idx, raw_idx, v_type, v_data in attrs:
        attr_bytes.extend(
            struct.pack("<IIIHBBI", ns_idx, aname_idx, raw_idx, 8, 0, v_type, v_data)
        )
    return node_hdr + attr_ext + bytes(attr_bytes)


def _make_end_element(name_idx: int, line_num: int = 0) -> bytes:
    """Build a RES_XML_END_ELEMENT_TYPE chunk."""
    return struct.pack(
        "<HHIIIII",
        RES_XML_END_ELEMENT_TYPE,
        16,
        24,
        line_num,
        NO_INDEX,
        NO_INDEX,
        name_idx,
    )


def patch_android_manifest(manifest_bytes: bytes) -> tuple[bytes, str]:
    """
    Patch binary AndroidManifest.xml so that:
      1. <application android:hasCode="true"> (if it was false)
      2. Required FGS + notification <uses-permission> tags exist
      3. <service android:name="com.kernelpulse.PulseForegroundService"
                  android:exported="false"
                  android:foregroundServiceType="dataSync" /> is declared inside <application>
    """
    if len(manifest_bytes) < 8:
        return manifest_bytes, "manifest too small"

    file_type, file_hdr_size, file_size = struct.unpack_from("<HHI", manifest_bytes, 0)
    if file_type != RES_XML_TYPE:
        return manifest_bytes, f"not binary AXML (type=0x{file_type:04x})"

    attr_ids, fgs_data_sync = resolve_android_constants()

    # Split into chunks
    sp_chunk: bytes | None = None
    rm_chunk: bytes | None = None
    xml_chunks: list[bytes] = []

    off = file_hdr_size
    limit = min(len(manifest_bytes), file_size)
    while off + 8 <= limit:
        ctype, _chdr, csize = struct.unpack_from("<HHI", manifest_bytes, off)
        if csize < 8 or off + csize > limit:
            break
        chunk = manifest_bytes[off : off + csize]
        if ctype == RES_STRING_POOL_TYPE and sp_chunk is None:
            sp_chunk = chunk
        elif ctype == RES_XML_RESOURCE_MAP_TYPE and rm_chunk is None:
            rm_chunk = chunk
        else:
            xml_chunks.append(chunk)
        off += csize

    if sp_chunk is None:
        return manifest_bytes, "missing string pool"

    strings, sp_flags, style_count, styles_tail = _decode_string_pool(sp_chunk)
    res_ids: list[int] = []
    if rm_chunk is not None:
        _rt, rm_hdr, rm_size = struct.unpack_from("<HHI", rm_chunk, 0)
        cnt = (rm_size - rm_hdr) // 4
        res_ids = list(struct.unpack_from(f"<{cnt}I", rm_chunk, rm_hdr))

    # Inspect existing manifest contents
    existing_perms: set[str] = set()
    has_pulse_service = False
    android_ns_idx: int | None = None
    patched_has_code = False

    for chunk in xml_chunks:
        ctype, chdr, _csize = struct.unpack_from("<HHI", chunk, 0)
        if ctype == RES_XML_START_NAMESPACE_TYPE:
            _prefix, uri = struct.unpack_from("<II", chunk, chdr)
            if uri < len(strings) and strings[uri] == ANDROID_NS:
                android_ns_idx = uri
        elif ctype == RES_XML_START_ELEMENT_TYPE:
            _ns, name_idx, attr_start, attr_size, attr_count = struct.unpack_from("<IIHHH", chunk, chdr)
            elem = strings[name_idx] if name_idx < len(strings) else ""
            attrs_base = chdr + attr_start
            for i in range(attr_count):
                aoff = attrs_base + i * attr_size
                _a_ns, a_name, a_raw, _vs, _vr, v_type, v_data = struct.unpack_from("<IIIHBBI", chunk, aoff)
                is_name_attr = (a_name < len(res_ids) and res_ids[a_name] == attr_ids["name"]) or (
                    a_name < len(strings) and strings[a_name] == "name"
                )
                if is_name_attr:
                    val_str = ""
                    if v_type == TYPE_STRING and v_data < len(strings):
                        val_str = strings[v_data]
                    elif a_raw < len(strings):
                        val_str = strings[a_raw]
                    if elem == "uses-permission" and val_str:
                        existing_perms.add(val_str)
                    elif elem == "service" and "PulseForegroundService" in val_str:
                        has_pulse_service = True

    missing_perms = [p for p in REQUIRED_PERMISSIONS if p not in existing_perms]

    # Step 1: Ensure all needed resource-mapped attribute names exist in [0..len(res_ids)-1]
    # Inserting at len(res_ids) shifts all existing string indices >= orig_res_len!
    orig_res_len = len(res_ids)
    needed_attrs: list[tuple[str, int]] = []
    for attr_name in ("name", "exported", "foregroundServiceType"):
        rid = attr_ids[attr_name]
        if rid not in res_ids:
            needed_attrs.append((attr_name, rid))

    shift_count = len(needed_attrs)
    if shift_count > 0:
        for offset, (attr_name, rid) in enumerate(needed_attrs):
            pos = orig_res_len + offset
            strings.insert(pos, attr_name)
            res_ids.insert(pos, rid)

    def remap_idx(idx: int) -> int:
        if idx == NO_INDEX:
            return NO_INDEX
        if shift_count > 0 and idx >= orig_res_len:
            return idx + shift_count
        return idx

    if shift_count > 0:
        xml_chunks = [_remap_chunk_strings(c, remap_idx) for c in xml_chunks]
        if android_ns_idx is not None:
            android_ns_idx = remap_idx(android_ns_idx)

    # Helper to get or append a plain string (never shifts any existing index)
    def get_or_add_str(val: str) -> int:
        for i, s in enumerate(strings):
            if s == val:
                return i
        strings.append(val)
        return len(strings) - 1

    def get_attr_idx(attr_name: str) -> int:
        rid = attr_ids[attr_name]
        return res_ids.index(rid)

    if android_ns_idx is None:
        android_ns_idx = get_or_add_str(ANDROID_NS)

    # Step 2: Flip <application android:hasCode="false"> -> true in-place if present
    for idx, chunk in enumerate(xml_chunks):
        ctype, chdr, _csize = struct.unpack_from("<HHI", chunk, 0)
        if ctype == RES_XML_START_ELEMENT_TYPE:
            _ns, name_idx, attr_start, attr_size, attr_count = struct.unpack_from("<IIHHH", chunk, chdr)
            elem = strings[name_idx] if name_idx < len(strings) else ""
            if elem == "application":
                buf = bytearray(chunk)
                attrs_base = chdr + attr_start
                for i in range(attr_count):
                    aoff = attrs_base + i * attr_size
                    _a_ns, a_name, _a_raw, _vs, _vr, v_type, v_data = struct.unpack_from("<IIIHBBI", buf, aoff)
                    is_has_code = (
                        (a_name < len(res_ids) and res_ids[a_name] == attr_ids["hasCode"])
                        or (a_name < len(strings) and strings[a_name] == "hasCode")
                    )
                    if is_has_code and v_type == TYPE_INT_BOOLEAN and v_data == 0:
                        struct.pack_into("<I", buf, aoff + 16, 0xFFFFFFFF)
                        patched_has_code = True
                xml_chunks[idx] = bytes(buf)
                break

    # Step 3: Insert missing <uses-permission> right before <application>
    added_perms: list[str] = []
    if missing_perms:
        uses_perm_tag_idx = get_or_add_str("uses-permission")
        attr_name_idx = get_attr_idx("name")
        app_start_pos = None
        for i, chunk in enumerate(xml_chunks):
            ctype, chdr, _ = struct.unpack_from("<HHI", chunk, 0)
            if ctype == RES_XML_START_ELEMENT_TYPE:
                _ns, name_idx = struct.unpack_from("<II", chunk, chdr)
                if name_idx < len(strings) and strings[name_idx] == "application":
                    app_start_pos = i
                    break
        if app_start_pos is not None:
            perm_chunks: list[bytes] = []
            for perm in missing_perms:
                perm_val_idx = get_or_add_str(perm)
                perm_chunks.append(
                    _make_start_element(
                        uses_perm_tag_idx,
                        [(android_ns_idx, attr_name_idx, perm_val_idx, TYPE_STRING, perm_val_idx)],
                    )
                )
                perm_chunks.append(_make_end_element(uses_perm_tag_idx))
                added_perms.append(perm)
            xml_chunks[app_start_pos:app_start_pos] = perm_chunks

    # Step 4: Insert <service android:name="com.kernelpulse.PulseForegroundService" ... />
    # right before </application>
    added_service = False
    if not has_pulse_service:
        service_tag_idx = get_or_add_str("service")
        svc_name_val_idx = get_or_add_str(SERVICE_CLASS)

        # Build attributes sorted in ascending Android resource ID order
        svc_attr_specs = [
            (
                attr_ids["name"],
                (android_ns_idx, get_attr_idx("name"), svc_name_val_idx, TYPE_STRING, svc_name_val_idx),
            ),
            (
                attr_ids["exported"],
                (android_ns_idx, get_attr_idx("exported"), NO_INDEX, TYPE_INT_BOOLEAN, 0),
            ),
            (
                attr_ids["foregroundServiceType"],
                (
                    android_ns_idx,
                    get_attr_idx("foregroundServiceType"),
                    NO_INDEX,
                    TYPE_INT_HEX,
                    fgs_data_sync,
                ),
            ),
        ]
        svc_attr_specs.sort(key=lambda item: item[0])
        svc_attrs = [spec[1] for spec in svc_attr_specs]

        app_end_pos = None
        for i in range(len(xml_chunks) - 1, -1, -1):
            ctype, chdr, _ = struct.unpack_from("<HHI", xml_chunks[i], 0)
            if ctype == RES_XML_END_ELEMENT_TYPE:
                _ns, name_idx = struct.unpack_from("<II", xml_chunks[i], chdr)
                if name_idx < len(strings) and strings[name_idx] == "application":
                    app_end_pos = i
                    break

        if app_end_pos is not None:
            svc_chunks = [
                _make_start_element(service_tag_idx, svc_attrs),
                _make_end_element(service_tag_idx),
            ]
            xml_chunks[app_end_pos:app_end_pos] = svc_chunks
            added_service = True

    # Re-assemble binary AXML
    new_sp = _encode_string_pool(
        strings,
        sp_flags,
        style_count=style_count,
        styles_tail=styles_tail,
        remap_fn=remap_idx if shift_count > 0 else None,
    )
    new_rm = (
        struct.pack("<HHI", RES_XML_RESOURCE_MAP_TYPE, 8, 8 + len(res_ids) * 4)
        + (struct.pack(f"<{len(res_ids)}I", *res_ids) if res_ids else b"")
    )
    body = new_sp + new_rm + b"".join(xml_chunks)
    out_bytes = struct.pack("<HHI", RES_XML_TYPE, 8, 8 + len(body)) + body

    info = (
        f"patched_hasCode={patched_has_code}, added_service={added_service}, "
        f"added_perms={len(added_perms)}, fgsAttr=0x{attr_ids['foregroundServiceType']:08x}, "
        f"fgsType=0x{fgs_data_sync:x}"
    )
    return out_bytes, info


def verify_with_aapt2(apk_path: str) -> None:
    """If aapt2 is installed (GitHub Actions), parse the patched manifest to guarantee validity."""
    android_home = os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT")
    if not android_home:
        return
    aapt2_bins = sorted(glob.glob(os.path.join(android_home, "build-tools", "*", "aapt2")))
    if not aapt2_bins:
        return
    aapt2 = aapt2_bins[-1]
    res = subprocess.run(
        [aapt2, "dump", "xmltree", apk_path, "--file", "AndroidManifest.xml"],
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        print("aapt2 manifest verification FAILED:\n", res.stderr, file=sys.stderr)
        sys.exit(1)
    if SERVICE_CLASS not in res.stdout:
        print("aapt2 verification FAILED: PulseForegroundService not found in AndroidManifest.xml", file=sys.stderr)
        sys.exit(1)
    print("aapt2 verified AndroidManifest.xml OK:")
    for line in res.stdout.splitlines():
        if any(k in line for k in ("uses-permission", "FOREGROUND_SERVICE", "POST_NOTIFICATIONS", "hasCode", "service", "PulseForegroundService", "foregroundServiceType", "exported")):
            print(" ", line.strip())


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
                data, manifest_info = patch_android_manifest(data)
            zi = zipfile.ZipInfo(item.filename, date_time=item.date_time)
            zi.compress_type = item.compress_type
            zi.external_attr = item.external_attr
            zout.writestr(zi, data)

        # Store classes.dex uncompressed so zipalign -f 4 aligns it cleanly for ART
        zout.write(dex_path, target_dex, compress_type=zipfile.ZIP_STORED)

    shutil.move(tmp_apk, apk_path)
    print(f"Injected {target_dex} into {apk_path} ({manifest_info})")
    verify_with_aapt2(apk_path)


if __name__ == "__main__":
    main()
