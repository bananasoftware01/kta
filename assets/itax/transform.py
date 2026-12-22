#!/usr/bin/env python3
"""
Tax declaration (Tờ khai thuế / iTaxViewer) XML transformation engine.
Transforms standard GDT XML into formatted HTML using official iTaxViewer XSLTs.
"""

import os
import sys
import re
import json
import base64
import subprocess
import tarfile
import urllib.parse
import tempfile
from pathlib import Path
from datetime import datetime
from ssl import DER_cert_to_PEM_cert
import xml.etree.ElementTree as ET
import lxml.etree as lxml_ET
BASE_DIR = Path(__file__).resolve().parent

# Vietnamese number-to-words helpers
CHU_SO = ["không", "một", "hai", "ba", "bốn", "năm", "sáu", "bảy", "tám", "chín"]
TIEN = ["", "nghìn", "triệu", "tỷ", "nghìn tỷ", "triệu tỷ"]

def doc_so_3_chu_so(baso: int) -> str:
    tram = int(baso // 100)
    chuc = int((baso % 100) // 10)
    donvi = int(baso % 10)
    kq = ""
    if tram == 0 and chuc == 0 and donvi == 0:
        return ""
    if tram != 0:
        kq += CHU_SO[tram] + " trăm "
        if chuc == 0 and donvi != 0:
            kq += "lẻ "
    if chuc != 0 and chuc != 1:
        kq += CHU_SO[chuc] + " mươi "
        if chuc == 0 and donvi != 0:
            kq += "lẻ "
    if chuc == 1:
        kq += "mười "
    if donvi == 1:
        if chuc != 0 and chuc != 1:
            kq += "mốt "
        else:
            kq += CHU_SO[donvi] + " "
    elif donvi == 5:
        if chuc == 0:
            kq += CHU_SO[donvi] + " "
        else:
            kq += "lăm "
    elif donvi != 0:
        kq += CHU_SO[donvi] + " "
    return kq.strip()

def doc_tien_bang_chu(so_tien) -> str:
    try:
        so = int(float(str(so_tien).replace(".", "").replace(",", ".")))
    except Exception:
        return ""
    if so == 0:
        return "Không đồng"
    if so < 0:
        return "Âm " + doc_tien_bang_chu(abs(so)).lower()
    
    vi_tri = []
    tmp = so
    while tmp > 0:
        vi_tri.append(tmp % 1000)
        tmp = tmp // 1000
        
    kq = []
    for i in range(len(vi_tri) - 1, -1, -1):
        baso = vi_tri[i]
        if baso > 0:
            chu = doc_so_3_chu_so(baso)
            don_vi = TIEN[i] if i < len(TIEN) else ""
            kq.append(f"{chu} {don_vi}".strip())
    res = " ".join(kq).strip() + " đồng"
    return res[0].upper() + res[1:]

def format_cert_date(raw: str) -> str:
    try:
        s = re.sub(r"\s+", " ", raw.strip())
        dt = datetime.strptime(s, "%b %d %H:%M:%S %Y GMT")
        return dt.strftime("%d/%m/%Y")
    except Exception:
        return raw

def extract_signature_info(xml_raw: str) -> dict:
    """Extracts digital signature details from standard XML-DSig element."""
    try:
        tree = ET.fromstring(xml_raw)
        cert_el = tree.find(".//{http://www.w3.org/2000/09/xmldsig#}X509Certificate")
        if cert_el is None or not cert_el.text:
            return {"has_sig": False}
        
        der = base64.b64decode(cert_el.text.strip())
        pem = DER_cert_to_PEM_cert(der)
        
        proc = subprocess.run(
            ["openssl", "x509", "-noout", "-subject", "-issuer", "-dates"],
            input=pem,
            capture_output=True,
            text=True
        )
        out = proc.stdout
        
        def get_field(line, key):
            m = re.search(r"(?:^|[,\s])" + key + r"\s*=\s*([^,\n]+)", line)
            return m.group(1).strip() if m else ""
            
        subject_line = ""
        issuer_line = ""
        not_before = ""
        not_after = ""
        for l in out.splitlines():
            if l.startswith("subject="):
                subject_line = l
            elif l.startswith("issuer="):
                issuer_line = l
            elif l.startswith("notBefore="):
                not_before = l.replace("notBefore=", "").strip()
            elif l.startswith("notAfter="):
                not_after = l.replace("notAfter=", "").strip()
                
        signer = get_field(subject_line, "CN")
        mst = get_field(subject_line, "UID").replace("MST:", "").strip()
        issuer = get_field(issuer_line, "CN") or get_field(issuer_line, "O")
        
        sig_time = tree.findtext(".//{http://kekhaithue.gdt.gov.vn/TKhaiThue}ngayKy") or \
                   tree.findtext(".//ngayKy") or ""
        if not sig_time:
            for el in tree.iter():
                if "signingtime" in el.tag.lower() and el.text:
                    sig_time = el.text.strip()
                    break

        return {
            "has_sig": True,
            "valid": True,
            "signer": signer,
            "mst": mst,
            "issuer": issuer,
            "signedAt": sig_time,
            "validFrom": format_cert_date(not_before),
            "validTo": format_cert_date(not_after),
            "rawValidFrom": not_before,
            "rawValidTo": not_after,
        }
    except Exception as e:
        return {"has_sig": False, "error": str(e)}

class CaseInsensitiveResolver(lxml_ET.Resolver):
    """
    Resolves XSL include/import hrefs case-insensitively on case-sensitive filesystems (Linux).
    """
    def resolve(self, url, pubid, context):
        clean_url = urllib.parse.unquote(url)
        if clean_url.startswith("file://"):
            clean_url = clean_url[7:]
        p = Path(clean_url)
        if not p.is_file():
            parent = p.parent
            if parent.is_dir():
                target_lower = p.name.lower()
                for child in parent.iterdir():
                    if child.name.lower() == target_lower:
                        return self.resolve_filename(str(child), context)
        return None

def resolve_file_case_insensitive(base: Path, rel_str: str) -> Path:
    """Resolves relative file path case-insensitively component by component."""
    clean = rel_str.replace("data/", "").replace("data\\", "").replace("\\", "/")
    parts = Path(clean).parts
    curr = base
    for part in parts:
        if part in [".", ""]:
            continue
        direct = curr / part
        if direct.exists():
            curr = direct
        else:
            matched = False
            part_lower = part.lower()
            if curr.is_dir():
                for child in curr.iterdir():
                    if child.name.lower() == part_lower:
                        curr = child
                        matched = True
                        break
            if not matched:
                curr = direct
    return curr

def fix_case_symlinks(data_dir: Path):
    """Creates symlinks for common casing variations on case-sensitive filesystems (Linux)."""
    try:
        marker = data_dir / ".case_fixed"
        if marker.exists():
            return
        for root, dirs, files in os.walk(data_dir):
            root_path = Path(root)
            for f in files:
                f_lower = f.lower()
                variations = set([f_lower])
                if f_lower == "tkhaifooter.xsl":
                    variations.add("TKhaiFooter.xsl")
                elif f_lower == "tkhaiheader.xsl":
                    variations.add("TKhaiHeader.xsl")
                elif f_lower == "tbaoheader.xsl":
                    variations.add("TBaoHeader.xsl")
                elif f_lower == "tbaofooter.xsl":
                    variations.add("TBaoFooter.xsl")
                elif f_lower == "common.xsl":
                    variations.add("Common.xsl")
                for var in variations:
                    if var != f:
                        var_path = root_path / var
                        if not var_path.exists():
                            try:
                                var_path.symlink_to(f)
                            except Exception:
                                pass
        try:
            marker.touch()
        except Exception:
            pass
    except Exception as e:
        sys.stderr.write(f"Warning fixing case symlinks: {e}\n")

def resolve_data_dir() -> Path:
    """Finds or extracts iTaxViewer data folder."""
    # 1. Custom ENV
    env_dir = os.environ.get("ITAX_DATA_DIR")
    if env_dir and Path(env_dir).exists() and (Path(env_dir) / "DMucTKhai.xml").exists():
        d = Path(env_dir)
        fix_case_symlinks(d)
        return d
        
    # 2. Local repo data folder
    repo_data = BASE_DIR / "data"
    if repo_data.exists() and (repo_data / "DMucTKhai.xml").exists():
        fix_case_symlinks(repo_data)
        return repo_data
        
    # 3. Cached data in the OS temp folder
    tmp_root = Path(tempfile.gettempdir())
    tmp_data = tmp_root / "itax-data"
    if tmp_data.exists() and (tmp_data / "DMucTKhai.xml").exists():
        fix_case_symlinks(tmp_data)
        return tmp_data
        
    # 4. Fallback to Wine iTaxViewer if present (Mac/Linux local dev)
    fallback_wine = Path.home() / ".wine/drive_c/Program Files/iTaxViewer/data"
    if fallback_wine.exists() and (fallback_wine / "DMucTKhai.xml").exists():
        return fallback_wine
        
    # 5. Extract from data.tar.gz if available
    tar_path = BASE_DIR / "data.tar.gz"
    if tar_path.exists():
        tmp_data.mkdir(parents=True, exist_ok=True)
        try:
            with tarfile.open(tar_path, "r:gz") as tar:
                tar.extractall(path=str(tmp_root))
            if (tmp_data / "DMucTKhai.xml").exists():
                fix_case_symlinks(tmp_data)
                return tmp_data
            # In case tar root is named 'data'
            unpacked_data = tmp_root / "data"
            if unpacked_data.exists() and (unpacked_data / "DMucTKhai.xml").exists():
                fix_case_symlinks(unpacked_data)
                return unpacked_data
        except Exception as e:
            sys.stderr.write(f"Warning: Failed to extract data.tar.gz: {e}\n")
            
    # Default fallback
    d = repo_data if repo_data.exists() else fallback_wine
    fix_case_symlinks(d)
    return d

def transform_tax_xml(xml_bytes: bytes) -> dict:
    """Core translation: maps Tax XML -> XSLT -> HTML with ihtkk helpers."""
    xml_str = xml_bytes.decode("utf-8", errors="replace")
    sig_info = extract_signature_info(xml_str)
    
    root_raw = ET.fromstring(xml_str)
    # Strip namespace for simplified element path evaluation in XSLT
    xml_clean = re.sub(r"""\s+xmlns=(["\x27])[^"\x27]*\1""", "", xml_str, count=1)
    
    ma_tkhai = ""
    pban = ""
    loai = "C"
    so_lan = ""
    ten_tkhai = ""
    mst = ""
    ten_nnt = ""
    cqt = ""
    kieu_ky = ""
    ky_kkhai = ""
    ngay_lap = ""
    ngay_ky = ""
    
    for el in root_raw.iter():
        tag = el.tag.split("}")[-1]
        val = el.text.strip() if el.text else ""
        if tag == "maTKhai" and not ma_tkhai:
            ma_tkhai = val
        elif tag == "pbanTKhaiXML" and not pban:
            pban = val
        elif tag == "loaiTKhai" and not loai:
            loai = val or "C"
        elif tag == "soLan" and not so_lan:
            so_lan = val
        elif tag == "tenTKhai" and not ten_tkhai:
            ten_tkhai = val
        elif tag == "mst" and not mst:
            mst = val
        elif tag == "tenNNT" and not ten_nnt:
            ten_nnt = val
        elif tag in ["tenCQTNoiNop", "tenCQT"] and not cqt:
            cqt = val
        elif tag == "kieuKy" and not kieu_ky:
            kieu_ky = val
        elif tag == "kyKKhai" and not ky_kkhai:
            ky_kkhai = val
        elif tag == "ngayLapTKhai" and not ngay_lap:
            ngay_lap = val
        elif tag == "ngayKy" and not ngay_ky:
            ngay_ky = val
            
    if not ma_tkhai:
        raise ValueError("Không tìm thấy mã tờ khai (<maTKhai>) trong tài liệu XML.")
        
    data_dir = resolve_data_dir()
    catalog_path = data_dir / "DMucTKhai.xml"
    if not catalog_path.exists():
        raise FileNotFoundError(f"Danh mục tờ khai không tồn tại tại: {catalog_path}")
        
    catalog = ET.parse(str(catalog_path))
    xslt_rel = None
    
    # 1. Match exact maTKhai, pbanTKhai and loaiTKhai
    for tk in catalog.iter():
        if tk.tag.endswith("TKhai"):
            if (tk.attrib.get("maTKhai") == ma_tkhai and 
                (not pban or tk.attrib.get("pbanTKhai") == pban) and 
                tk.attrib.get("loaiTKhai") == loai):
                for child in tk:
                    if child.tag.endswith("XSLT") and child.text:
                        xslt_rel = child.text.strip().replace("\\", "/")
                        break
                if xslt_rel:
                    break
                
    # 2. Fallback match maTKhai and pbanTKhai
    if not xslt_rel:
        for tk in catalog.iter():
            if tk.tag.endswith("TKhai"):
                if tk.attrib.get("maTKhai") == ma_tkhai and (not pban or tk.attrib.get("pbanTKhai") == pban):
                    for child in tk:
                        if child.tag.endswith("XSLT") and child.text:
                            xslt_rel = child.text.strip().replace("\\", "/")
                            break
                    if xslt_rel:
                        break
                        
    # 3. Fallback match just maTKhai
    if not xslt_rel:
        for tk in catalog.iter():
            if tk.tag.endswith("TKhai") and tk.attrib.get("maTKhai") == ma_tkhai:
                for child in tk:
                    if child.tag.endswith("XSLT") and child.text:
                        xslt_rel = child.text.strip().replace("\\", "/")
                        break
                if xslt_rel:
                    break
                    
    # 4. Fallback: mẫu biểu mới (Thông tư 89/2026/TT-BTC) chưa có XSLT trong bộ dữ
    #    liệu iTaxViewer đi kèm. Dùng XSLT của mẫu tương đương đời trước để vẫn xem
    #    trước được nội dung tờ khai (các chỉ tiêu mới sẽ không hiển thị).
    if not xslt_rel:
        legacy_ma_tkhai = {
            "2032": "842",  # 01/GTGT (TT89/2026) -> 01/GTGT (TT80/2021)
        }.get(ma_tkhai)
        if legacy_ma_tkhai:
            for tk in catalog.iter():
                if tk.tag.endswith("TKhai") and tk.attrib.get("maTKhai") == legacy_ma_tkhai:
                    for child in tk:
                        if child.tag.endswith("XSLT") and child.text:
                            xslt_rel = child.text.strip().replace("\\", "/")
                            break
                if xslt_rel:
                    break

    if not xslt_rel:
        raise ValueError(f"Không tìm thấy mẫu biểu XSLT cho mã tờ khai {ma_tkhai} (phiên bản {pban}).")
        
    xslt_file = resolve_file_case_insensitive(data_dir, xslt_rel)
    if not xslt_file.exists():
        raise FileNotFoundError(f"Tập tin XSLT không tồn tại: {xslt_file}")

    # Register ihtkk custom functions namespace for XSLT
    ns = lxml_ET.FunctionNamespace("http://www.nhantokhai.gdt.gov.vn/xslt")
    ns.prefix = "ihtkk"

    @ns
    def kyTinhThue(context, kyKKhai, kieuKy, tuNgay, denNgay):
        k = getattr(kieuKy[0], "text", "") if (kieuKy and hasattr(kieuKy[0], "text")) else str(kieuKy or "")
        val = getattr(kyKKhai[0], "text", "") if (kyKKhai and hasattr(kyKKhai[0], "text")) else str(kyKKhai or "")
        if k == "Q" and "/" in val:
            q, y = val.split("/")[:2]
            return f"Quý {q} năm {y}"
        elif k == "M" and "/" in val:
            m, y = val.split("/")[:2]
            return f"Tháng {m} năm {y}"
        elif k == "Y":
            return f"Năm {val}"
        return val

    @ns
    def formatNumber(context, val):
        v = getattr(val[0], "text", "") if (val and hasattr(val[0], "text")) else str(val or "")
        try:
            f = float(v.replace(",", "."))
            return f"{f:,.0f}".replace(",", ".")
        except Exception:
            return v

    @ns
    def stringDatetime(context, val, fmt):
        return getattr(val[0], "text", "") if (val and hasattr(val[0], "text")) else str(val or "")

    @ns
    def DocTienBangChu(context, val):
        v = getattr(val[0], "text", "") if (val and hasattr(val[0], "text")) else str(val or "")
        return doc_tien_bang_chu(v)

    @ns
    def DocSo3ChuSo(context, val):
        try:
            return doc_so_3_chu_so(int(str(val)))
        except Exception:
            return ""

    @ns
    def getKHBM(context, val):
        return "01/GTGT"

    @ns
    def getTenCT(context, val):
        return ""

    xml_doc = lxml_ET.fromstring(xml_clean.encode("utf-8"))
    parser = lxml_ET.XMLParser()
    parser.resolvers.add(CaseInsensitiveResolver())
    xslt_doc = lxml_ET.parse(str(xslt_file), parser=parser)
    transform = lxml_ET.XSLT(xslt_doc)
    res_doc = transform(xml_doc)
    html_output = str(res_doc)
    
    # Format kỳ kê khai label for human display
    ky_display = ky_kkhai
    if kieu_ky == "Q" and "/" in ky_kkhai:
        q, y = ky_kkhai.split("/")[:2]
        ky_display = f"Quý {q} năm {y}"
    elif kieu_ky == "M" and "/" in ky_kkhai:
        m, y = ky_kkhai.split("/")[:2]
        ky_display = f"Tháng {m} năm {y}"
    elif kieu_ky == "Y":
        ky_display = f"Năm {ky_kkhai}"
        
    return {
        "success": True,
        "title": ten_tkhai or f"Tờ khai thuế mã {ma_tkhai}",
        "maTKhai": ma_tkhai,
        "pban": pban,
        "loai": loai,
        "soLan": so_lan,
        "mst": mst,
        "tenNNT": ten_nnt,
        "cqt": cqt,
        "kieuKy": kieu_ky,
        "kyKKhai": ky_display,
        "ngayLap": ngay_lap,
        "ngayKy": ngay_ky,
        "html": html_output,
        "signature": sig_info,
        "xslt": str(xslt_rel),
    }

def _local(tag: str) -> str:
    return tag.split("}")[-1]


def _string_datetime_value(val, fmt: str) -> str:
    raw = getattr(val[0], "text", "") if (val and hasattr(val[0], "text")) else str(val or "")
    raw = (raw or "").strip()
    if not raw:
        return ""
    date_part = raw
    time_part = ""
    if "T" in raw:
        date_part, time_part = raw.split("T", 1)
    elif " " in raw:
        date_part, time_part = raw.split(" ", 1)
    if "-" in date_part:
        parts = date_part.split("-")
        y, m, d = (parts + ["", "", ""])[:3]
    elif "/" in date_part:
        parts = date_part.split("/")
        d, m, y = (parts + ["", "", ""])[:3]
    else:
        return raw
    hh = mi = ss = ""
    if time_part:
        tparts = time_part.split(":")
        hh = tparts[0] if len(tparts) > 0 else ""
        mi = tparts[1] if len(tparts) > 1 else ""
        ss = tparts[2][:2] if len(tparts) > 2 else ""
    if fmt == "dd/mm/yyyy":
        return f"{d}/{m}/{y}"
    if fmt == "dd":
        return d
    if fmt == "mm":
        return m
    if fmt == "yyyy":
        return y
    if fmt == "hh:mi":
        return f"{hh}:{mi}"
    if fmt == "dmy":
        return f"Ngày{d} tháng {m} năm {y}"
    if fmt == "hh":
        return hh
    if fmt == "mi":
        return mi
    if fmt == "ii":
        return ss
    return raw


def _register_ihtkk_namespace():
    ns = lxml_ET.FunctionNamespace("http://www.nhantokhai.gdt.gov.vn/xslt")
    ns.prefix = "ihtkk"

    @ns
    def kyTinhThue(context, kyKKhai, kieuKy, tuNgay, denNgay):
        k = getattr(kieuKy[0], "text", "") if (kieuKy and hasattr(kieuKy[0], "text")) else str(kieuKy or "")
        val = getattr(kyKKhai[0], "text", "") if (kyKKhai and hasattr(kyKKhai[0], "text")) else str(kyKKhai or "")
        if k == "Q" and "/" in val:
            q, y = val.split("/")[:2]
            return f"Quý {q} năm {y}"
        elif k == "M" and "/" in val:
            m, y = val.split("/")[:2]
            return f"Tháng {m} năm {y}"
        elif k == "Y":
            return f"Năm {val}"
        return val

    @ns
    def formatNumber(context, val):
        v = getattr(val[0], "text", "") if (val and hasattr(val[0], "text")) else str(val or "")
        try:
            f = float(v.replace(",", "."))
            return f"{f:,.0f}".replace(",", ".")
        except Exception:
            return v

    @ns
    def stringDatetime(context, val, fmt):
        try:
            return _string_datetime_value(val, str(fmt))
        except Exception:
            return ""

    @ns
    def DocTienBangChu(context, val):
        v = getattr(val[0], "text", "") if (val and hasattr(val[0], "text")) else str(val or "")
        return doc_tien_bang_chu(v)

    @ns
    def DocSo3ChuSo(context, val):
        try:
            return doc_so_3_chu_so(int(str(val)))
        except Exception:
            return ""

    @ns
    def getKHBM(context, val):
        return "01/GTGT"

    @ns
    def getTenCT(context, val):
        return ""


def _find_catalog(data_dir: Path, name: str):
    direct = data_dir / name
    if direct.exists():
        return direct
    lower = name.lower()
    if data_dir.is_dir():
        for child in data_dir.iterdir():
            if child.name.lower() == lower:
                return child
    return direct


def transform_tbao_xml(xml_str: str) -> dict:
    sig_info = extract_signature_info(xml_str)
    root_raw = ET.fromstring(xml_str)
    ma_tbao = ""
    pban = ""
    ten_tbao = ""
    so_tbao = ""
    ngay_tbao = ""
    for el in root_raw.iter():
        tag = _local(el.tag)
        val = el.text.strip() if el.text else ""
        if tag == "maTBao" and not ma_tbao:
            ma_tbao = val
        elif tag == "pbanTBao" and not pban:
            pban = val
        elif tag == "tenTBao" and not ten_tbao:
            ten_tbao = val
        elif tag == "soTBao" and not so_tbao:
            so_tbao = val
        elif tag == "ngayTBao" and not ngay_tbao:
            ngay_tbao = val
    if not ma_tbao:
        raise ValueError("Không tìm thấy mã thông báo (<maTBao>) trong tài liệu XML.")
    data_dir = resolve_data_dir()
    catalog_path = _find_catalog(data_dir, "DMucTbao.xml")
    if not catalog_path.exists():
        raise FileNotFoundError(f"Danh mục thông báo không tồn tại tại: {catalog_path}")
    catalog = ET.parse(str(catalog_path))
    xslt_rel = None
    candidates = []
    for tb in catalog.iter():
        if tb.tag.endswith("TBao") and tb.attrib.get("maTBao") == ma_tbao:
            candidates.append(tb)
    chosen = None
    for tb in candidates:
        if not pban or tb.attrib.get("pbanTBao") == pban:
            chosen = tb
            break
    if chosen is None and candidates:
        chosen = candidates[0]
    if chosen is not None:
        for child in chosen:
            if child.tag.endswith("XSLT") and child.text:
                xslt_rel = child.text.strip().replace("\\", "/")
                break
    if not xslt_rel:
        raise ValueError(f"Không tìm thấy mẫu biểu XSLT cho mã thông báo {ma_tbao} (phiên bản {pban}).")
    xslt_file = resolve_file_case_insensitive(data_dir, xslt_rel)
    if not xslt_file.exists():
        raise FileNotFoundError(f"Tập tin XSLT không tồn tại: {xslt_file}")
    _register_ihtkk_namespace()
    xml_clean = re.sub(r"""\s+xmlns=(["\x27])[^"\x27]*\1""", "", xml_str, count=1)
    xml_doc = lxml_ET.fromstring(xml_clean.encode("utf-8"))
    parser = lxml_ET.XMLParser()
    parser.resolvers.add(CaseInsensitiveResolver())
    xslt_doc = lxml_ET.parse(str(xslt_file), parser=parser)
    transform = lxml_ET.XSLT(xslt_doc)
    html_output = str(transform(xml_doc))
    return {
        "success": True,
        "title": ten_tbao or f"Thông báo thuế mã {ma_tbao}",
        "maTBao": ma_tbao,
        "pban": pban,
        "soTBao": so_tbao,
        "ngayTBao": ngay_tbao,
        "html": html_output,
        "signature": sig_info,
        "xslt": str(xslt_rel),
    }


def main():
    try:
        if len(sys.argv) > 1 and sys.argv[1] == "--sample":
            sample_file = BASE_DIR / "sample-tokhai.xml"
            if not sample_file.exists():
                print(json.dumps({"success": False, "error": "Sample file not found"}, ensure_ascii=False))
                return
            xml_bytes = sample_file.read_bytes()
        else:
            xml_bytes = sys.stdin.buffer.read()
            
        if not xml_bytes or len(xml_bytes.strip()) == 0:
            print(json.dumps({"success": False, "error": "Nội dung XML rỗng"}, ensure_ascii=False))
            return
        xml_text = xml_bytes.decode("utf-8", errors="replace")
        try:
            root_tag = _local(ET.fromstring(xml_text).tag)
        except Exception:
            root_tag = ""
        if root_tag in ("TBaoThueDTu", "TBaoThue"):
            result = transform_tbao_xml(xml_text)
        else:
            result = transform_tax_xml(xml_bytes)
        print(json.dumps(result, ensure_ascii=False))
    except Exception as e:
        print(json.dumps({"success": False, "error": str(e)}, ensure_ascii=False))

if __name__ == "__main__":
    main()
