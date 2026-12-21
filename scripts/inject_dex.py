import os
import shutil
import sys
import zipfile


def main() -> None:
    if len(sys.argv) < 3:
        sys.exit(0)

    apk_path, dex_path = sys.argv[1], sys.argv[2]
    if not os.path.exists(dex_path):
        sys.exit(0)

    tmp_apk = apk_path + ".tmp"
    with zipfile.ZipFile(apk_path, "r") as zin, zipfile.ZipFile(
        tmp_apk, "w", zipfile.ZIP_DEFLATED
    ) as zout:
        names = set(zin.namelist())
        idx = 2
        while f"classes{idx}.dex" in names:
            idx += 1
        target_dex = f"classes{idx}.dex"

        for item in zin.infolist():
            if item.filename.startswith("META-INF/"):
                continue
            data = zin.read(item.filename)
            zi = zipfile.ZipInfo(item.filename, date_time=item.date_time)
            zi.compress_type = item.compress_type
            zi.external_attr = item.external_attr
            zout.writestr(zi, data)

        zout.write(dex_path, target_dex)

    shutil.move(tmp_apk, apk_path)
    print("Injected", target_dex, "into", apk_path)


if __name__ == "__main__":
    main()
