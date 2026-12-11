// The official GDT invoice rendition, generated from the hddt web project's
// `lib/xml-to-html.ts` (the file behind `app/doc-file-xml`), lines 1..1632 with
// the `export` keywords stripped — i.e. the same generator, the same CSS, the
// same markup the web app shows. Regenerate with:
//
//   sed -n '1,1632p' ../hddt/lib/xml-to-html.ts | sed 's/^export //' > rendition.ts
//   ../hddt/node_modules/.bin/tsc rendition.ts --target es2020 --module none --outFile rendition.js --skipLibCheck
//
// It defines `generateHtmlFromDetail(json)` and friends as page globals; the app
// runs it inside the viewer's web view (see `ui/official.rs`).
function numberToVietnameseWords(n) {
    if (isNaN(n) || n === 0)
        return 'Không đồng';
    if (n < 0)
        return 'Âm ' + numberToVietnameseWords(Math.abs(n));
    const units = ['', 'một', 'hai', 'ba', 'bốn', 'năm', 'sáu', 'bảy', 'tám', 'chín'];
    const scales = ['', 'nghìn', 'triệu', 'tỷ', 'nghìn tỷ', 'triệu tỷ'];
    function readGroup(num) {
        const hundred = Math.floor(num / 100);
        const remainder = num % 100;
        const ten = Math.floor(remainder / 10);
        const unit = remainder % 10;
        let result = '';
        if (hundred > 0 || num >= 100) {
            result += units[hundred] + ' trăm ';
            if (ten === 0 && unit > 0)
                result += 'lẻ ';
        }
        if (ten > 0) {
            if (ten === 1)
                result += 'mười ';
            else
                result += units[ten] + ' mươi ';
        }
        if (unit > 0) {
            if (ten > 0 && unit === 1)
                result += 'mốt ';
            else if (ten > 0 && unit === 5)
                result += 'lăm ';
            else
                result += units[unit] + ' ';
        }
        return result.trim();
    }
    let totalNum = Math.floor(n);
    let scaleIndex = 0;
    const parts = [];
    while (totalNum > 0) {
        const group = totalNum % 1000;
        if (group > 0) {
            const groupStr = readGroup(group);
            const scaleStr = scales[scaleIndex];
            parts.unshift((groupStr + ' ' + scaleStr).trim());
        }
        totalNum = Math.floor(totalNum / 1000);
        scaleIndex++;
    }
    const words = parts.join(' ').trim();
    if (!words)
        return 'Không đồng';
    const capitalized = words.charAt(0).toUpperCase() + words.slice(1);
    return capitalized + ' đồng./.';
}
const entityMap = {
    á: '&aacute;',
    Á: '&Aacute;',
    à: '&agrave;',
    À: '&Agrave;',
    ã: '&atilde;',
    Ã: '&Atilde;',
    é: '&eacute;',
    É: '&Eacute;',
    è: '&egrave;',
    È: '&Egrave;',
    ê: '&ecirc;',
    Ê: '&Ecirc;',
    í: '&iacute;',
    Í: '&Iacute;',
    ì: '&igrave;',
    Ì: '&Igrave;',
    ó: '&oacute;',
    Ó: '&Oacute;',
    ò: '&ograve;',
    Ò: '&Ograve;',
    ô: '&ocirc;',
    Ô: '&Ocirc;',
    õ: '&otilde;',
    Õ: '&Otilde;',
    ú: '&uacute;',
    Ú: '&Uacute;',
    ù: '&ugrave;',
    Ù: '&Ugrave;',
    ý: '&yacute;',
    Ý: '&Yacute;',
    â: '&acirc;',
    Â: '&Acirc;',
    '&': '&amp;',
};
function encodeLatinEntities(str) {
    if (!str)
        return '';
    const decoded = str.replace(/&amp;/g, '&');
    return decoded.replace(/[áÁàÀãÃéÉèÈêÊíÍìÌóÓòÒôÔõÕúÚùÙýÝâÂ&]/g, (m) => entityMap[m] || m);
}
function formatCurrency(val) {
    if (val === null || val === undefined || val === '')
        return '';
    const num = typeof val === 'number' ? val : parseFloat(String(val).replace(',', '.'));
    if (isNaN(num))
        return '';
    return new Intl.NumberFormat('vi-VN').format(num);
}
function formatDate(dateStr) {
    if (!dateStr)
        return { day: '...', month: '...', year: '...' };
    const match = dateStr.match(/^(\d{4})-(\d{2})-(\d{2})/);
    if (match) {
        return { day: match[3], month: match[2], year: match[1] };
    }
    const date = new Date(dateStr);
    if (isNaN(date.getTime())) {
        return { day: '...', month: '...', year: '...' };
    }
    return {
        day: date.getDate().toString().padStart(2, '0'),
        month: (date.getMonth() + 1).toString().padStart(2, '0'),
        year: date.getFullYear().toString(),
    };
}
function parseTaxRate(tsuatStr) {
    if (!tsuatStr)
        return 0;
    const s = tsuatStr.trim();
    const sLower = s.toLowerCase();
    if (sLower === 'kct' ||
        sLower === 'kknt' ||
        sLower === 'ktt' ||
        sLower === 'khong' ||
        sLower.includes('không chịu thuế') ||
        sLower.includes('không tính thuế') ||
        sLower.includes('không kê khai')) {
        return 0;
    }
    const match = s.match(/([0-9]+(?:[.,][0-9]+)?)\s*%/);
    if (match) {
        const num = parseFloat(match[1].replace(',', '.'));
        return Number.isFinite(num) ? num / 100 : 0;
    }
    const numMatch = s.match(/([0-9]+(?:[.,][0-9]+)?)/);
    if (numMatch) {
        const num = parseFloat(numMatch[1].replace(',', '.'));
        if (Number.isFinite(num)) {
            return num > 1 ? num / 100 : num;
        }
    }
    return 0;
}
/**
 * Universal XML-to-JSON converter
 */
function convertXmlToJson(xmlContent) {
    if (!xmlContent || typeof xmlContent !== 'string')
        return {};
    const trimmed = xmlContent.trim();
    if (!trimmed)
        return {};
    const extractTag = (xml, tag) => {
        const match = xml.match(new RegExp(`<${tag}[^>]*>([\\s\\S]*?)</${tag}>`, 'i'));
        return match ? match[1].trim() : '';
    };
    const extractAllTags = (xml, tag) => {
        const regex = new RegExp(`<${tag}[^>]*>([\\s\\S]*?)</${tag}>`, 'gi');
        const results = [];
        let match;
        while ((match = regex.exec(xml)) !== null) {
            results.push(match[1].trim());
        }
        return results;
    };
    const parseNum = (val) => {
        if (!val)
            return 0;
        return parseFloat(val.replace(',', '.')) || 0;
    };
    const parseNumOrNull = (val) => {
        if (val === '' || val === null || val === undefined)
            return null;
        const n = parseFloat(val.replace(',', '.'));
        return isNaN(n) ? null : n;
    };
    const dlHDonXml = extractTag(trimmed, 'DLHDon');
    const hdonXml = extractTag(trimmed, 'HDon');
    const invoiceRoot = dlHDonXml || hdonXml || trimmed;
    const nBanXml = extractTag(invoiceRoot, 'NBan') || extractTag(trimmed, 'NBan');
    const nMuaXml = extractTag(invoiceRoot, 'NMua') || extractTag(trimmed, 'NMua');
    const ttChungXml = extractTag(invoiceRoot, 'TTChung') || extractTag(trimmed, 'TTChung');
    const tToanXml = extractTag(invoiceRoot, 'TToan') || extractTag(trimmed, 'TToan');
    const products = extractAllTags(trimmed, 'HHDVu').map((el, idx) => {
        const ten = extractTag(el, 'THHDVu') || extractTag(el, 'Ten');
        const ltsuat = extractTag(el, 'TSuat') || extractTag(el, 'LTSuat');
        return {
            stt: parseInt(extractTag(el, 'STT')) || idx + 1,
            tchat: parseInt(extractTag(el, 'TChat')) || 1,
            ten,
            dvtinh: extractTag(el, 'DVTinh') || '',
            sluong: parseNumOrNull(extractTag(el, 'SLuong')),
            dgia: parseNumOrNull(extractTag(el, 'DGia')),
            stckhau: parseNumOrNull(extractTag(el, 'STCKhau')),
            ltsuat: ltsuat || '8%',
            tsuat: parseTaxRate(ltsuat),
            thtien: parseNum(extractTag(el, 'ThTien') || extractTag(el, 'THTien')),
            mhhdvu: extractTag(el, 'MHHDVu') || undefined,
        };
    });
    const thttltsuat = extractAllTags(tToanXml || trimmed, 'LTSuat').map((el) => ({
        tsuat: extractTag(el, 'TSuat') || extractTag(el, 'LTSuat'),
        thtien: extractTag(el, 'ThTien') || extractTag(el, 'THTien'),
        tthue: extractTag(el, 'TThue'),
    }));
    const nbcksText = extractTag(trimmed, 'X509SubjectName') || extractTag(trimmed, 'Signature') || null;
    const nkyText = extractTag(trimmed, 'SigningTime') || null;
    const mccqtText = extractTag(trimmed, 'MCCQT') || null;
    const qrcodeText = extractTag(trimmed, 'DLQRCode') || null;
    const parseTTin = (xmlSnippet) => {
        if (!xmlSnippet)
            return [];
        return extractAllTags(xmlSnippet, 'TTin').map((tin) => ({
            ttruong: extractTag(tin, 'TTruong'),
            kdlieu: extractTag(tin, 'KDLieu'),
            dlieu: extractTag(tin, 'DLieu'),
        }));
    };
    // Document-level TTKhac: in DLHDon (outside NDHDon), or in HDon (outside DLHDon), or in TTChung
    const dlWithoutND = dlHDonXml ? dlHDonXml.replace(/<NDHDon[^>]*>[\s\S]*?<\/NDHDon>/gi, '') : '';
    const hdonWithoutDL = trimmed.replace(/<DLHDon[^>]*>[\s\S]*?<\/DLHDon>/gi, '');
    const docTTKhacXmls = [
        ...extractAllTags(dlWithoutND, 'TTKhac'),
        ...extractAllTags(hdonWithoutDL, 'TTKhac'),
        ...extractAllTags(ttChungXml, 'TTKhac'),
    ];
    const nBanTTKhacXml = extractTag(nBanXml, 'TTKhac') || extractTag(nBanXml, 'NBTTKhac');
    const nMuaTTKhacXml = extractTag(nMuaXml, 'TTKhac') || extractTag(nMuaXml, 'NMTTKhac') || extractTag(trimmed, 'NMTTKhac');
    const tToanTTKhacXml = extractTag(tToanXml, 'TTTTKhac') || extractTag(tToanXml, 'TTKhac') || extractTag(trimmed, 'TTTTKhac');
    const cttKhacXml = extractTag(ttChungXml, 'CTTKhac') || extractTag(trimmed, 'CTTKhac');
    const docItems = docTTKhacXmls.flatMap(parseTTin);
    const nBanItems = parseTTin(nBanTTKhacXml);
    const nMuaItems = parseTTin(nMuaTTKhacXml);
    const tToanItems = parseTTin(tToanTTKhacXml);
    const cttItems = parseTTin(cttKhacXml);
    // If no document-level TTKhac found, fallback to any TTKhac in root
    const allDocTTKhacItems = docItems.length > 0 ? docItems : parseTTin(extractTag(trimmed, 'TTKhac'));
    // Merge document items and seller extra items into ttkhac, deduplicating by ttruong
    const seenTtkhac = new Set();
    const mergedTtkhac = [];
    for (const item of [...allDocTTKhacItems, ...nBanItems]) {
        const key = (item.ttruong || '').trim().toLowerCase();
        if (key && !seenTtkhac.has(key)) {
            seenTtkhac.add(key);
            mergedTtkhac.push(item);
        }
        else if (!key) {
            mergedTtkhac.push(item);
        }
    }
    const msttcgpVal = extractTag(ttChungXml, 'MSTTCGP') ||
        extractTag(trimmed, 'MSTTCGP') ||
        extractTag(ttChungXml, 'TVANDNKNTT') ||
        extractTag(ttChungXml, 'TVanDNKNTT') ||
        extractTag(trimmed, 'TVANDNKNTT') ||
        null;
    const tvandnknttVal = extractTag(ttChungXml, 'TVANDNKNTT') ||
        extractTag(ttChungXml, 'TVanDNKNTT') ||
        extractTag(trimmed, 'TVANDNKNTT') ||
        extractTag(ttChungXml, 'MSTTCGP') ||
        extractTag(trimmed, 'MSTTCGP') ||
        null;
    const mhdonVal = extractTag(ttChungXml, 'MHDon') ||
        extractTag(trimmed, 'MHDon') ||
        null;
    return {
        nbmst: extractTag(nBanXml, 'MST') || extractTag(trimmed, 'NBMST'),
        nbten: extractTag(nBanXml, 'Ten') || extractTag(trimmed, 'NBTen'),
        nbdchi: extractTag(nBanXml, 'DChi') || extractTag(trimmed, 'NBDChi'),
        nbsdthoai: extractTag(nBanXml, 'SDThoai') || '',
        nbstkhoan: extractTag(nBanXml, 'STKNHang') || '',
        nbtnhang: extractTag(nBanXml, 'TNHang') || '',
        nbdctdtu: extractTag(nBanXml, 'DCTDTu') || '',
        nbfax: extractTag(nBanXml, 'Fax') || '',
        nbmchg: extractTag(nBanXml, 'MCHang') || '',
        nbtchg: extractTag(nBanXml, 'TCHang') || '',
        nmmst: extractTag(nMuaXml, 'MST') || extractTag(trimmed, 'NMMST') || '',
        nmten: extractTag(nMuaXml, 'Ten') || extractTag(nMuaXml, 'HVTNMHang') || extractTag(trimmed, 'NMTen') || '',
        nmdchi: extractTag(nMuaXml, 'DChi') || extractTag(trimmed, 'NMDChi') || '',
        nmtnmua: extractTag(nMuaXml, 'HVTNMHang') || '',
        nmdvcqhnsnn: extractTag(nMuaXml, 'MDVCQHVNSNN') || '',
        nmcccd: extractTag(nMuaXml, 'CCCDan') || extractTag(nMuaXml, 'CCCD') || extractTag(nMuaXml, 'CMND') || extractTag(nMuaXml, 'SHChieu') || extractTag(trimmed, 'NMCCCD') || '',
        nmshchieu: extractTag(nMuaXml, 'SHChieu') || '',
        nmstkhoan: extractTag(nMuaXml, 'STKNHang') || '',
        nmtnhang: extractTag(nMuaXml, 'TNHang') || '',
        khmshdon: extractTag(ttChungXml, 'KHMSHDon') || extractTag(trimmed, 'KHMSHDon') || '1',
        khhdon: extractTag(ttChungXml, 'KHHDon') || extractTag(trimmed, 'KHHDon'),
        shdon: extractTag(ttChungXml, 'SHDon') || extractTag(trimmed, 'SHDon'),
        tdlap: extractTag(ttChungXml, 'NLap') || extractTag(ttChungXml, 'TDLap') || extractTag(trimmed, 'NLap') || extractTag(trimmed, 'TDLap'),
        thdon: extractTag(ttChungXml, 'THDon') || 'HOÁ ĐƠN GIÁ TRỊ GIA TĂNG',
        dvtte: extractTag(ttChungXml, 'DVTTe') || 'VND',
        thtttoan: extractTag(ttChungXml, 'HTTToan') || extractTag(ttChungXml, 'THTTToan') || 'TM/CK',
        sbke: extractTag(ttChungXml, 'SBKe') || '',
        ngaybke: extractTag(ttChungXml, 'NgayBKe') || '',
        tgtcthue: parseNum(extractTag(tToanXml, 'TgTCThue') || extractTag(tToanXml, 'TGTCTHue') || extractTag(tToanXml, 'TgTTTBSo')),
        tgtthue: parseNum(extractTag(tToanXml, 'TgTThue') || extractTag(tToanXml, 'TGTThue')),
        tgtphi: parseNum(extractTag(tToanXml, 'TgTPhi')),
        ttcktmai: parseNum(extractTag(tToanXml, 'TTCKTMai') || extractTag(tToanXml, 'TTCKMai')),
        tgtttbso: parseNum(extractTag(tToanXml, 'TgTTTBSo') || extractTag(tToanXml, 'TGTTTBSo')),
        tgtttbchu: extractTag(tToanXml, 'TgTTTBChu') || extractTag(tToanXml, 'TGTTTBChu'),
        hdhhdvu: products,
        thttltsuat,
        nbcks: nbcksText,
        nky: nkyText,
        gdtCheckCode: mccqtText,
        dlQRCode: qrcodeText,
        msttcgp: msttcgpVal,
        tvandnkntt: tvandnknttVal,
        mhdon: mhdonVal,
        ttkhac: mergedTtkhac,
        cttkhac: cttItems,
        ttttkhac: tToanItems,
        nmttkhac: nMuaItems,
        nbttkhac: nBanItems,
    };
}
/**
 * Exact official GDT e-invoice head and CSS stylesheet
 */
const OFFICIAL_GDT_HEAD_HTML = `<html>
<head>
<META http-equiv="Content-Type" content="text/html; charset=UTF-8">
<meta http-equiv="Content-Type" content="text/html; charset=UTF-8">
<title>H&oacute;a Đơn Điện Tử</title>
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<meta http-equiv="X-UA-Compatible" content="IE=Edge">
<script type="text/javascript" src="details.js"></script>
<style>
                    * {
                    box-sizing: border-box;
                    -moz-box-sizing: border-box;
                    }

                    body {
                    width: 100%;
                    height: 100%;
                    margin: 0 auto;
                    padding: 0;
                    font-size: 13pt;
                    }

                    .print-page {
                    width: 210mm;
                    min-height: 297mm;
                    margin: 0mm auto;
                    }

                    .main-page {
                    max-width: 210mm;
                    padding: 20px 20px 10px;
                    margin: auto;
                    background-color: #ffffff;
                    background-image: url(viewinvoice-bg.jpg);
                    background-repeat: no-repeat;
                    background-position: center center;
                    background-size: 180%;
                    border: 3px double rgba(145, 87, 21, 0.69);
                    line-height: 1.5;
                    box-shadow: rgb(222 226 230 / 70%) 0px 0px 9px 2px;
                    }

                    canvas {
                    display: inline-block
                    }

                    html {
                    font-size: 100%
                    }

                    .heading-content .main-title {
                    font-size: 20pt;
                    text-align: center;
                    display: block;
                    font-weight: bold;
                    text-transform: uppercase;
                    }

                    .heading-content p {
                    font-size: 13pt;
                    text-align: right;
                    }

                    .heading-content p.day {
                    text-align: center;
                    display: block;
                    }

                    .day .mg-bottom {
                    margin-bottom: 8px !important;
                    text-align: center;
                    }

                    .heading-content .top-content {
                    display: flex;
                    justify-content: space-between;
                    }

                    .heading-content .code-content {
                    display: inline-block;
                    }

                    .heading-content .code-ms {
                    display: flex;
                    font-size: 12pt;
                    }

                    .vip-divide {
                    width: 100%;
                    height: 0;
                    border-bottom: 1px solid rgba(145, 87, 21, 0.69);
                    }

                    .flex-li {
                    display: flex;
                    }

                    .content-info {
                    padding-top: 5px;
                    }

                    .content-info .list-fill-out {
                    list-style: none;
                    padding-inline-start: 0;
                    margin-top: 5px;
                    margin-bottom: 5px;
                    }

                    .content-info .list-fill-out li {
                    font-size: 13pt;
                    }

                    .content-info .tx-money {
                    text-align: right;
                    }

                    .content-info .square-list {
                    display: flex;
                    flex-wrap: wrap;
                    align-items: center;
                    padding: 10px 0px;
                    }

                    .content-info .square-list ul {
                    display: flex;
                    flex-wrap: wrap;
                    padding-left: 25px;
                    }

                    .content-info .square-list ul li {
                    width: 35px;
                    height: 35px;
                    display: block;
                    border-left: 1px solid #000;
                    border-top: 1px solid #000;
                    border-bottom: 1px solid #000;
                    }

                    .content-info .square-list ul li:last-child {
                    border-right: 1px solid #000;
                    }

                    .table-horizontal-wrapper {
                    display: flex;
                    justify-content: space-between;
                    }

                    .res-tb {
                    border-collapse: collapse;
                    border-spacing: 0px;
                    width: 100%;
                    overflow-x: auto;
                    margin: 10px 0px;
                    min-width: 250px;
                    }

                    .res-tb tr td {
                    border: 1px solid black;
                    padding: 6px 4px 6px 4px;
                    vertical-align: baseline;
                    }

                    .res-tb tr td.tx-center {
                    text-align: center;
                    }

                    .res-tb tr td.tx-left {
                    text-align: left;
                    }

                    .res-tb tr td.tx-right {
                    text-align: right;
                    }

                    .res-tb thead tr th {
                    border: 1px solid black;
                    vertical-align: middle;
                    padding: 6px 4px 6px 4px;
                    }

                    .res-tb thead tr th.tb-stt {
                    width: 70px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-thh {
                    width: 200px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-dvt {
                    width: 100px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-sl {
                    width: 80px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-dg {
                    width: 80px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-ts {
                    width: 80px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-ttct {
                    width: 250px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-stt2 {
                    width: 70px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-thh2 {
                    width: 160px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-dvt2 {
                    width: 90px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-sl2 {
                    width: 60px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-dg2 {
                    width: 60px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-ts2 {
                    width: 70px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-ttct2 {
                    width: 190px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-dvtt {
                    width: 70px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-tg {
                    width: 70px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-ttgd {
                    width: 170px;
                    text-align: center;
                    }

                    .res-tb thead tr th.tb-ctgd {
                    width: 170px;
                    text-align: center;
                    }

                    .ft-sign {
                    padding-top: 20px;
                    }

                    .ft-sign .sign-dx {
                    display: flex;
                    flex-wrap: wrap;
                    justify-content: space-around;
                    align-items: flex-start;
                    }

                    .ft-sign .sign-dx h3 p {
                    text-align: center;
                    font-size: 13pt;
                    font-weight: 100;
                    }

                    .ft-sign .sign-dx h3 p:nth-child(2) {
                    font-size: 14px;
                    font-weight: normal;
                    }

                    .ft-sign .fd-end {
                    padding-top: 120px;
                    text-align: center;
                    }

                    .ft-sign .appendix {
                    padding-top: 120px;
                    }

                    .ft-sign .appendix .apen-ul {
                    display: flex;
                    flex-wrap: wrap;
                    list-style: none;
                    }

                    .ft-sign .appendix .apen-ul li {
                    margin-right: 25px;
                    }

                    .ft-sign .appendix .apen-ul li:last-child {
                    margin-right: unset;
                    }

                    .sign-box {
                    width: 260px !important;
                    padding: 5px !important;
                    border: 2px solid #23b709 !important;
                    background-image: url("sign-check.jpg") !important;
                    background-repeat: no-repeat !important;
                    background-position: right 45px bottom 10px !important;
                    background-size: 70px 60px !important;
                    margin-top: 10px !important;
                    font-weight: 500;
                    }

                    .sign-box span {
                    color: #23b709 !important;
                    font-size: 13pt !important;
                    text-align: left !important;
                    display: block;
                    }

                    .data-item-auto-w {
                    display: flex;
                    justify-content: left;
                    align-items: flex-start;
                    font-size: 13pt;
                    color: rgba(0, 0, 0, 0.85);
                    }

                    .data-item-auto-w .di-label {
                    min-height: 25px;
                    height: auto;
                    border-bottom: 1px dashed transparent;
                    display: flex;
                    align-items: flex-start;
                    }

                    .data-item-auto-w .di-value {
                    box-sizing: border-box;
                    flex: 1;
                    min-height: 25px;
                    display: flex;
                    align-items: flex-start;
                    padding-left: 5px;
                    height: auto;
                    justify-content: center;
                    }

                    .data-item {
                    width: 100%;
                    display: flex;
                    justify-content: left;
                    align-items: flex-start;
                    font-size: 13pt;
                    color: rgba(0, 0, 0, 0.85);
                    }

                    .data-item .di-label {
                    min-height: 25px;
                    height: auto;
                    border-bottom: 1px dashed transparent;
                    display: flex;
                    align-items: flex-start;
                    }

                    .data-item .di-value {
                    box-sizing: border-box;
                    flex: 1;
                    min-height: 25px;
                    // border-bottom: 1px dashed #e8e8e8;
                    display: flex;
                    align-items: flex-start;
                    padding-left: 5px;
                    height: auto;
                    justify-content: unset;
                    }

                    .space {
                    display: inline-block;
                    width: 20px;
                    height: 1px;
                    }

                    .data-text {
                    width: 100%;
                    font-size: 13pt;
                    color: rgba(0, 0, 0, 0.85);
                    }

                    @page {
                    size: A4;
                    margin: 0 !important;
                    }

                    @media print {
                    * {
                    -webkit-print-color-adjust: exact;
                    print-color-adjust: exact;
                    }
                    body {
                    width: auto;
                    height: auto;
                    margin: 0 auto;
                    }
                    table tr,
                    td {
                    page-break-inside: avoid;
                    }
                    table thead {
                    display: table-row-group !important;
                    }
                    .table-horizontal-wrapper {
                    page-break-inside: avoid;
                    padding-top: 5px;
                    }
                    .main-page {
                    margin: 0;
                    width: initial;
                    min-height: 296mm;
                    background: none;
                    border: none;
                    }
                    .ft-sign {
                    page-break-inside: avoid !important;
                    page-break-after: auto;
                    }
                    .fd-end {
                    padding-top: 0 !important;
                    }
                    }

                    body {
                    width: 100%;
                    height: 100%;
                    margin: 0 auto;
                    padding: 0;
                    font-size: 13pt;
                    }

                    .bg-container {
                    position: fixed;
                    width: 100%;
                    height: 100%;
                    z-index: 0;
                    background-color: #ffffff;
                    background-image: url("viewinvoice-bg.jpg");
                    background-repeat: no-repeat;
                    background-position: center;
                    background-size: 250%;
                    border: 3px double rgba(145, 87, 21, 0.69);
                    top: 0px;
                    left: 0px;
                    }

                    .print-page {
                    width: 210mm;
                    min-height: 297mm;
                    margin: 0mm auto;
                    }

                    .main-page {
                    font-family: "Times New Roman";
                    padding: 20px;
                    line-height: 1.5;
                    position: relative;
                    z-index: 1;
                    border: 3px double rgba(145, 87, 21, 0.69);
                    }

                    .heading-ct {
                    width: 100%;
                    }

                    .heading-ct .code {
                    display: block;
                    text-align: right;
                    font-size: 13pt;
                    padding-bottom: 5px;
                    }

                    .heading-ct .lg-plan {
                    display: flex;
                    justify-content: space-between;
                    }

                    .heading-ct .lg-plan div {
                    text-align: center;
                    }

                    .heading-ct h5 {
                    margin: 0;
                    padding: 0;
                    margin-bottom: 0.5rem;
                    }

                    .pop-content {
                    padding-top: 0px;
                    }

                    .pop-content .content-head {
                    text-align: center;
                    }

                    .pop-content .content-head h5 {
                    display: flex;
                    justify-content: center;
                    font-size: 16px;
                    }

                    .pop-content .content-head h5 i {
                    font-weight: normal;
                    }

                    .pop-content .content-info {
                    padding-top: 0px;
                    }

                    .pop-content .content-info ul {
                    list-style: none;
                    padding: 0;
                    }

                    .pop-content .content-info .sign-end {
                    display: block;
                    text-align: right;
                    }

                    .pop-content .content-info .sign-flex {
                    display: flex;
                    flex-direction: column;
                    justify-content: flex-end;
                    align-items: flex-end;
                    text-align: center;
                    padding-top: 14px;
                    }

                    .res-tb {
                    border-collapse: collapse;
                    border-spacing: 0;
                    width: 100%;
                    margin-top: 10px;
                    margin-bottom: 10px;
                    }

                    .res-tb tr td {
                    border: 1px solid black;
                    padding: 6px 4px 6px 4px;
                    vertical-align: baseline;
                    }

                    .res-tb tr td.tx-center {
                    text-align: center;
                    }

                    .res-tb thead tr th {
                    border: 1px solid black;
                    vertical-align: middle;
                    /* white-space: nowrap; */
                    padding: 6px 4px 6px 4px;
                    }

                    .res-tb thead tr th.tb-rs-nb {
                    width: 150px;
                    }

                    .res-tb thead tr th.tb-rs-kh {
                    width: 300px;
                    }

                    .res-tb thead tr th.tb-rs-shd {
                    width: 250px;
                    }

                    .res-tb thead tr th.tb-rs-nhd {
                    width: 200px;
                    }

                    .res-tb thead tr th.tb-rs-lap {
                    width: 250px;
                    }

                    .res-tb thead tr th.tb-rs-ldr {
                    width: 250px;
                    }

                    .get-plus::before {
                    content: "+"
                    }

                    .sign-box {
                    width: 260px !important;
                    padding: 5px !important;
                    border: 2px solid #23b709 !important;
                    background-image: url("sign-check.jpg") !important;
                    background-repeat: no-repeat !important;
                    background-position: right 45px bottom 10px !important;
                    background-size: 70px 60px !important;
                    margin-top: 10px !important;
                    font-weight: 500;
                    }

                    .span-sign-box {
                    display: inline !important;
                    }

                    .sign-box span {
                    color: #23b709 !important;
                    font-size: 13pt !important;
                    text-align: left !important;
                    display: block;
                    }

                    .data-item {
                    width: 100%;
                    display: flex;
                    justify-content: left;
                    align-items: flex-start;
                    font-size: 13pt;
                    color: #000;
                    margin-bottom: 10px;
                    }

                    .data-item .di-label {
                    min-height: 25px;
                    border-bottom: 1px dashed transparent;
                    display: flex;
                    align-items: flex-start;
                    }

                    .data-item .di-value {
                    min-height: 25px;
                    box-sizing: border-box;
                    flex: 1;
                    border-bottom: 1px dashed #e8e8e8;
                    display: flex;
                    align-items: flex-start;
                    padding-left: 10px;
                    justify-content: flex-start;
                    }

                    .sign-content b {
                    display: block;
                    }

                    .sign-content b {
                    display: block;
                    }

                    .sign-row {
                    padding-top: 20px;
                    display: flex;
                    justify-content: space-between;
                    }

                    .text-bold {
                    font-weight: bold;
                    }

                    .text-indent {
                    text-indent: 40px
                    }

                    .p-space {
                    text-indent: 30pt;
                    font-size: 13pt;
                    margin-bottom: 10px;
                    }

                    .p-no-space {
                    text-indent: 30pt;
                    font-size: 13pt;
                    margin-bottom: 0;
                    }

                    .justify {
                    text-align: justify;
                    }

                    .font-size-custome {
                    font-size: 12.5px !important;
                    }

                    @page {
                    size: A4;
                    margin: 0 !important;
                    }

                    @media print {
                    * {
                    -webkit-print-color-adjust: exact;
                    print-color-adjust: exact;
                    }
                    body {
                    width: auto;
                    height: auto;
                    margin: 0 auto;
                    }
                    table,
                    tr,
                    td {
                    page-break-inside: avoid;
                    }
                    .main-page {
                    margin: 0;
                    width: initial;
                    min-height: 296mm;
                    background: none;
                    border: none;
                    }
                    div>.page-break {
                    page-break-inside: avoid;
                    padding-top: 5px;
                    }
                    .sign-flex {
                    page-break-inside: avoid !important;
                    page-break-after: auto;
                    padding-top: 0 !important;
                    }
                    .sign-box {
                    line-height: 1.2 !important;
                    }
                    }

                    h3.tx-center,
                    h4.tx-center,
                    p.tx-center,
                    div.tx-center {
                    text-align: center;
                    }

                    .sign-hq {
                    margin-block-start: 1em;
                    margin-block-end: 1em;
                    }

                    .data-sub-item {
                        padding-left: 1em;
                    }
                </style>
</head>`;
/**
 * Generates official GDT e-invoice HTML matching 100% line by line with the official GDT template
 */
const generateHtmlFromDetail = (invoiceDetail) => {
    const invoiceDate = formatDate((invoiceDetail.tdlap ?? invoiceDetail.ntao ?? invoiceDetail.ncnhat));
    const subjectName = invoiceDetail.nbcks || invoiceDetail.nbten || '';
    const signingTime = invoiceDetail.nky || '';
    // Format 8-digit invoice number (e.g. 00000008)
    const rawShdon = invoiceDetail.shdon !== null && invoiceDetail.shdon !== undefined ? String(invoiceDetail.shdon) : '';
    const formattedShdon = /^\d+$/.test(rawShdon) ? rawShdon.padStart(8, '0') : rawShdon;
    const mccqt = invoiceDetail.gdtCheckCode || null;
    const thdonEncoded = invoiceDetail.thdon
        ? invoiceDetail.thdon.toLowerCase().includes('giá trị gia tăng')
            ? 'HO&Aacute; ĐƠN GI&Aacute; TRỊ GIA TĂNG'
            : encodeLatinEntities(invoiceDetail.thdon.toUpperCase())
        : 'HO&Aacute; ĐƠN GI&Aacute; TRỊ GIA TĂNG';
    const productsHtml = (invoiceDetail.hdhhdvu || [])
        .map((item) => {
        const tchatText = item.tchat === 2
            ? 'Khuyến mại'
            : item.tchat === 3
                ? 'Chiết khấu'
                : item.tchat === 4
                    ? 'Ghi chú, diễn giải'
                    : 'H&agrave;ng h&oacute;a, dịch vụ';
        return ('<tr>\n' +
            '<td class="tx-center">' +
            (item.stt ?? '') +
            '</td><td class="tx-left"><span>' +
            tchatText +
            '</span></td><td class="tx-left" style="max-width: 200px;word-wrap: break-word;"></td><td class="tx-left">' +
            encodeLatinEntities(item.ten ?? '') +
            '</td><td class="tx-left">' +
            encodeLatinEntities(item.dvtinh ?? '') +
            '</td><td class="tx-center">' +
            (item.sluong !== null && item.sluong !== undefined ? formatCurrency(item.sluong) : '') +
            '</td><td class="tx-center">' +
            (item.dgia !== null && item.dgia !== undefined ? formatCurrency(item.dgia) : '') +
            '</td><td class="tx-center">' +
            (item.stckhau !== null && item.stckhau !== undefined ? formatCurrency(item.stckhau) || '0' : '0') +
            '</td><td class="tx-center">\n' +
            '<HHDVu>' +
            (item.ltsuat ?? '') +
            '</HHDVu>\n' +
            '</td><td class="tx-center">' +
            formatCurrency(item.thtien ?? 0) +
            '</td>\n' +
            '</tr>');
    })
        .join('\n');
    const taxRowsHtml = (invoiceDetail.thttltsuat || [])
        .map((item) => '<tr>\n' +
        '<td class="tx-center">\n' +
        '<LTSuat>' +
        (item.tsuat ?? '') +
        '</LTSuat>\n' +
        '</td><td class="tx-center">' +
        formatCurrency(item.thtien ?? 0) +
        '</td><td class="tx-center">' +
        formatCurrency(item.tthue ?? 0) +
        '</td>\n' +
        '</tr>')
        .join('\n');
    const nbAccountHtml = invoiceDetail.nbstkhoan
        ? '<div>' +
            invoiceDetail.nbstkhoan +
            '\n                                                    &nbsp;&nbsp;&nbsp;\n                                                    ' +
            (invoiceDetail.nbtnhang ? encodeLatinEntities(invoiceDetail.nbtnhang) : '') +
            '</div>'
        : '<div>\n                                                    &nbsp;&nbsp;&nbsp;\n                                                    </div>';
    const nmAccountHtml = invoiceDetail.nmstkhoan
        ? invoiceDetail.nmstkhoan +
            (invoiceDetail.nmtnhang ? '\n                                                        ' + encodeLatinEntities(invoiceDetail.nmtnhang) : '') +
            '\n                                                        '
        : '                                                        &nbsp;&nbsp;&nbsp;\n                                                        ';
    const buyerCompany = (invoiceDetail.nmten || '').trim();
    const buyerPerson = (invoiceDetail.nmtnmua || '').trim();
    let buyerNameHtml = '';
    if (buyerPerson && buyerCompany && buyerPerson !== buyerCompany) {
        buyerNameHtml = `<li>
<div class="data-item">
<div class="di-label">
<span>T&ecirc;n người mua:</span>
</div>
<div class="di-value">
<div>${encodeLatinEntities(buyerCompany)}</div>
</div>
</div>
</li>
<li>
<div class="data-item">
<div class="di-label">
<span>Họ t&ecirc;n người mua:</span>
</div>
<div class="di-value">
<div>${encodeLatinEntities(buyerPerson)}</div>
</div>
</div>
</li>`;
    }
    else if (buyerPerson) {
        buyerNameHtml = `<li>
<div class="data-item">
<div class="di-label">
<span>Họ t&ecirc;n người mua:</span>
</div>
<div class="di-value">
<div>${encodeLatinEntities(buyerPerson)}</div>
</div>
</div>
</li>`;
    }
    else {
        buyerNameHtml = `<li>
<div class="data-item">
<div class="di-label">
<span>T&ecirc;n người mua:</span>
</div>
<div class="di-value">
<div>${encodeLatinEntities(buyerCompany)}</div>
</div>
</div>
</li>`;
    }
    const buyerTaxHtml = (invoiceDetail.nmmst && invoiceDetail.nmmst !== 'UNKNOWN' && invoiceDetail.nmmst !== 'null') ? `<li>
<div class="data-item">
<div class="di-label">
<span>M&atilde; số thuế:</span>
</div>
<div class="di-value">
<div>${invoiceDetail.nmmst}</div>
</div>
</div>
</li>` : '';
    const buyerDvcqHtml = invoiceDetail.nmdvcqhnsnn ? `<li>
<div class="data-item">
<div class="di-label">
<span>M&atilde; ĐVCQHVNSNN:</span>
</div>
<div class="di-value">
<div>${invoiceDetail.nmdvcqhnsnn}</div>
</div>
</div>
</li>` : '';
    const buyerCccdHtml = invoiceDetail.nmcccd ? `<li>
<div class="data-item">
<div class="di-label">
<span>CCCD:</span>
</div>
<div class="di-value">
<div>${invoiceDetail.nmcccd}</div>
</div>
</div>
</li>` : '';
    const buyerPassportHtml = invoiceDetail.nmshchieu ? `<li>
<div class="data-item">
<div class="di-label">
<span>Số hộ chiếu:</span>
</div>
<div class="di-value">
<div>${invoiceDetail.nmshchieu}</div>
</div>
</div>
</li>` : '';
    const bodyHtml = `<body>
<div class="main-page">
<div class="heading-content">
<div class="top-content">
<div style="width: 80px; min-height: 20px">
<div id="qrcodeTable"></div>
</div>
<div class="code-content">
<b>
                                    Mẫu số:
                                    ${invoiceDetail.khmshdon ?? ''}</b>
<br>
<b>
                                    K&yacute; hiệu:
                                    ${invoiceDetail.khhdon ?? ''}</b>
<br>
<b>
                                    Số:
                                    ${formattedShdon}</b>
</div>
</div>
<div class="title-heading">
<h2 class="main-title">
                                        ${thdonEncoded}
                                    </h2>
<p class="day">
<div class="day">
<p class="day">Ng&agrave;y ${invoiceDate.day} th&aacute;ng ${invoiceDate.month} năm ${invoiceDate.year}</p>
${mccqt ? `<p class="day">\n                                            MCCQT:\n                                            ${mccqt}</p>\n` : ''}</div>
</p>
</div>
</div>
<div class="vip-divide"></div>
<div class="content-info">
<ul class="list-fill-out">
<li>
<div class="data-item">
<div class="di-label">
<span>T&ecirc;n người b&aacute;n:</span>
</div>
<div class="di-value">
<div>${encodeLatinEntities(invoiceDetail.nbten ?? '')}</div>
</div>
</div>
</li>
<li>
<div class="data-item">
<div class="di-label">
<span>M&atilde; số thuế:</span>
</div>
<div class="di-value">
<div>${invoiceDetail.nbmst ?? ''}</div>
</div>
</div>
</li>
<li>
<div class="data-item">
<div class="di-label">
<span>M&atilde; cửa h&agrave;ng:</span>
</div>
<div class="di-value">
<div>${invoiceDetail.nbmchg ?? ''}</div>
</div>
</div>
</li>
<li>
<div class="data-item">
<div class="di-label">
<span>T&ecirc;n cửa h&agrave;ng:</span>
</div>
<div class="di-value">
<div>${encodeLatinEntities(invoiceDetail.nbtchg ?? '')}</div>
</div>
</div>
</li>
<li>
<div class="data-item">
<div class="di-label">
<span>Địa chỉ:</span>
</div>
<div class="di-value">
<div>${encodeLatinEntities(invoiceDetail.nbdchi ?? '')}</div>
</div>
</div>
</li>
<li>
<div class="data-item">
<div class="di-label">
<span>Điện thoại:</span>
</div>
<div class="di-value">
<div>${invoiceDetail.nbsdthoai ?? ''}</div>
</div>
</div>
</li>
<li>
<div class="data-item">
<div class="di-label">
<span>Số t&agrave;i khoản:</span>
</div>
<div class="di-value">
${nbAccountHtml}
</div>
</div>
</li>
<li>
<div class="vip-divide" style="margin: 5px 0;"></div>
</li>
${buyerNameHtml}${buyerTaxHtml ? `\n${buyerTaxHtml}` : ''}${buyerDvcqHtml ? `\n${buyerDvcqHtml}` : ''}${buyerCccdHtml ? `\n${buyerCccdHtml}` : ''}${buyerPassportHtml ? `\n${buyerPassportHtml}` : ''}
<li>
<div class="data-item">
<div class="di-label">
<span>Địa chỉ:</span>
</div>
<div class="di-value">
<div>${encodeLatinEntities(invoiceDetail.nmdchi ?? '')}</div>
</div>
</div>
</li>
<li>
<div class="data-item">
<div class="di-label">
<span>Số t&agrave;i khoản:</span>
</div>
<div class="di-value">
<div>
<div>
${nmAccountHtml}</div>
</div>
</div>
</div>
</li>
<li>
<div class="data-item">
<div class="di-label">
<span>H&igrave;nh thức thanh to&aacute;n:</span>
</div>
<div class="di-value">
<div>${invoiceDetail.thtttoan ?? 'TM/CK'}</div>
</div>
</div>
</li>
<li class="flex-li">
<div class="data-item" style="width: 50%">
<div class="di-label">
<span>Số bảng k&ecirc;:</span>
</div>
<div class="di-value">
<div>${invoiceDetail.sbke ?? ''}</div>
</div>
</div>
<div class="data-item" style="width: 50%">
<div class="di-label">
<span>Ng&agrave;y bảng k&ecirc;:</span>
</div>
<div class="di-value">
<div>${invoiceDetail.ngaybke ?? ''}</div>
</div>
</div>
</li>
</ul>
<table class="res-tb">
<thead style="text-align: center;">
<tr>
<th class="tb-stt">STT</th><th class="tb-stt">T&iacute;nh chất</th><th class="tb-stt">Loại h&agrave;ng ho&aacute; đặc trưng</th><th class="tb-thh">T&ecirc;n h&agrave;ng h&oacute;a, dịch vụ</th><th class="tb-dvt">Đơn vị t&iacute;nh</th><th class="tb-sl">Số lượng</th><th class="tb-dg">Đơn gi&aacute;</th><th class="tb-dg">Chiết khấu</th><th class="tb-ts">Thuế suất</th><th class="tb-ttct">Th&agrave;nh tiền chưa c&oacute; thuế GTGT</th>
</tr>
</thead>
<tbody>
${productsHtml}
</tbody>
</table>
<div class="table-horizontal-wrapper">
<div style="margin-right: 10;">
<table class="res-tb">
<thead style="text-align: center">
<tr>
<th>Thuế suất</th><th>Tổng tiền chưa thuế</th><th>Tổng tiền thuế</th>
</tr>
</thead>
<tbody>
${taxRowsHtml}
</tbody>
</table>
</div>
<div style="flex: 1">
<table class="res-tb">
<tbody>
<tr>
<td class="tx-center">
                                                Tổng tiền chưa thuế
                                                <br>
                                                (Tổng cộng th&agrave;nh tiền chưa c&oacute; thuế)
                                            </td><td class="tx-center" style="min-width: 200px; max-width: 300px;">${formatCurrency(invoiceDetail.tgtcthue)}</td>
</tr>
<tr>
<td class="tx-center">Tổng tiền thuế (Tổng cộng tiền thuế)</td><td class="tx-center" style="min-width: 200px; max-width: 300px">${formatCurrency(invoiceDetail.tgtthue)}</td>
</tr>
<tr>
<td class="tx-center">Tổng tiền ph&iacute;</td><td class="tx-center" style="min-width: 200px; max-width: 300px">${invoiceDetail.tgtphi ? formatCurrency(invoiceDetail.tgtphi) : '0'}</td>
</tr>
<tr>
<td class="tx-center">
                                                Tổng tiền chiết khấu thương mại
                                            </td><td class="tx-center" style="min-width: 200px; max-width: 300px">${invoiceDetail.ttcktmai ? formatCurrency(invoiceDetail.ttcktmai) : '0'}</td>
</tr>
<tr>
<td class="tx-center">
                                                Tổng tiền thanh to&aacute;n bằng số
                                            </td><td class="tx-center" style="min-width: 200px; max-width: 300px">${formatCurrency(invoiceDetail.tgtttbso)}</td>
</tr>
<tr>
<td class="tx-center">
                                                Tổng tiền thanh to&aacute;n bằng chữ
                                            </td><td class="tx-center" style="min-width: 200px; max-width: 300px">${encodeLatinEntities(invoiceDetail.tgtttbchu ?? '')}</td>
</tr>
</tbody>
</table>
</div>
</div>
</div>
<div class="vip-divide"></div>
<div class="ft-sign">
<div class="sign-dx">
<h3>
<p>NGƯỜI MUA H&Agrave;NG</p>
<p>
<i>(Chữ k&yacute; số (nếu c&oacute;))</i>
</p>
<td></td>
</h3>
<h3>
<p>NGƯỜI B&Aacute;N H&Agrave;NG</p>
<p>
<i>(Chữ k&yacute; điện tử, chữ k&yacute; số)</i>
</p>
${invoiceDetail.nbcks || invoiceDetail.nky
        ? `<div class="sign-box">\n<span>Signature Valid</span><span class="span-sign-box">K&yacute; bởi&nbsp;</span><span id="cks" class="span-sign-box">${encodeLatinEntities(subjectName)}</span><span></span><span class="span-sign-box">K&yacute; ng&agrave;y:&nbsp;</span><span class="span-sign-box">${signingTime}</span>\n</div>\n`
        : ''}</h3>
</div>
<div class="fd-end">
<p>
<i>(Cần kiểm tra, đối chiếu khi lập, nhận h&oacute;a đơn)</i>
</p>
</div>
</div>
</div>
${invoiceDetail.dlQRCode ? `<input type="hidden" id="qrcodeContent" value="${invoiceDetail.dlQRCode}">\n` : ''}</body>
</html>\n`;
    return `${OFFICIAL_GDT_HEAD_HTML}\n${bodyHtml}`;
};
/**
 * Converts XML string directly to official GDT HTML string
 */
function convertXmlToHtml(xmlContent) {
    const detail = convertXmlToJson(xmlContent);
    return generateHtmlFromDetail(detail);
}
/**
 * Builds standard InvoiceItem combining database columns with any parsed XML fields
 */
