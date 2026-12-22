use serde::{Deserialize, Deserializer, Serialize};

pub fn de_string<'de, D>(deserializer: D) -> std::result::Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s,
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    })
}

pub fn de_opt_string<'de, D>(deserializer: D) -> std::result::Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) if s.trim().is_empty() => None,
        serde_json::Value::String(s) => Some(s),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        other => Some(other.to_string()),
    })
}

pub fn de_vec_null<'de, D, T>(deserializer: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

pub fn de_opt_f64<'de, D>(deserializer: D) -> std::result::Result<Option<f64>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::Null => None,
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => {
            let s = s.trim().replace(',', ".");
            if s.is_empty() {
                None
            } else {
                s.parse::<f64>().ok()
            }
        }
        _ => None,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExtraField {
    #[serde(default, deserialize_with = "de_string")]
    pub ttruong: String,
    #[serde(default, deserialize_with = "de_string")]
    pub kdlieu: String,
    #[serde(default, deserialize_with = "de_string")]
    pub dlieu: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InvoiceItem {
    #[serde(default, deserialize_with = "de_string")]
    pub stt: String,
    #[serde(default, deserialize_with = "de_string")]
    pub mhhdvu: String,
    #[serde(default, deserialize_with = "de_string")]
    pub ten: String,
    #[serde(default, deserialize_with = "de_string")]
    pub dvtinh: String,
    #[serde(default, deserialize_with = "de_string")]
    pub sluong: String,
    #[serde(default, deserialize_with = "de_string")]
    pub dgia: String,
    #[serde(default, deserialize_with = "de_string")]
    pub ltsuat: String,
    #[serde(default, deserialize_with = "de_string")]
    pub tsuat: String,
    #[serde(default, deserialize_with = "de_string")]
    pub thtien: String,
    #[serde(default, deserialize_with = "de_string")]
    pub tthue: String,
    #[serde(default, deserialize_with = "de_string")]
    pub stckhau: String,
    #[serde(default, deserialize_with = "de_string")]
    pub tchat: String,
}

impl Default for InvoiceItem {
    fn default() -> Self {
        Self {
            stt: String::new(),
            mhhdvu: String::new(),
            ten: String::new(),
            dvtinh: String::new(),
            sluong: String::new(),
            dgia: String::new(),
            ltsuat: String::new(),
            tsuat: String::new(),
            thtien: String::new(),
            tthue: String::new(),
            stckhau: String::new(),
            tchat: "1".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Invoice {
    #[serde(default, deserialize_with = "de_string")]
    pub id: String,
    #[serde(default, deserialize_with = "de_string")]
    pub khmshdon: String,
    #[serde(default, deserialize_with = "de_string")]
    pub khhdon: String,
    #[serde(default, deserialize_with = "de_string")]
    pub shdon: String,
    #[serde(default, deserialize_with = "de_string")]
    pub tdlap: String,
    #[serde(default, deserialize_with = "de_string")]
    pub thdon: String,
    #[serde(default, deserialize_with = "de_string")]
    pub dvtte: String,
    #[serde(default, deserialize_with = "de_string")]
    pub htttoan: String,
    #[serde(default, deserialize_with = "de_string")]
    pub msttcgp: String,
    #[serde(default, deserialize_with = "de_string")]
    pub tvandnkntt: String,
    #[serde(default, deserialize_with = "de_string")]
    pub tentvandnkntt: String,
    #[serde(default, deserialize_with = "de_string")]
    pub mhdon: String,

    // Seller
    #[serde(default, deserialize_with = "de_string")]
    pub nbmst: String,
    #[serde(default, deserialize_with = "de_string")]
    pub nbten: String,
    #[serde(default, deserialize_with = "de_string")]
    pub nbdchi: String,
    #[serde(default, deserialize_with = "de_string")]
    pub nbsdthoai: String,
    #[serde(default, deserialize_with = "de_string")]
    pub nbdctdtu: String,
    #[serde(default, deserialize_with = "de_string")]
    pub nbstknhang: String,
    #[serde(default, deserialize_with = "de_string")]
    pub nbtnhang: String,

    // Buyer
    #[serde(default, deserialize_with = "de_string")]
    pub nmmst: String,
    #[serde(default, deserialize_with = "de_string")]
    pub nmten: String,
    #[serde(default, deserialize_with = "de_string")]
    pub nmdchi: String,
    #[serde(default, deserialize_with = "de_string")]
    pub nmsdthoai: String,
    #[serde(default, deserialize_with = "de_string")]
    pub nmdctdtu: String,
    #[serde(default, deserialize_with = "de_string")]
    pub nmtnmua: String,

    #[serde(default, deserialize_with = "de_opt_f64")]
    pub tgtcthue: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub tgtthue: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub tgtttbso: Option<f64>,
    #[serde(default, deserialize_with = "de_string")]
    pub tgtttbchu: String,

    #[serde(default, alias = "hdhhdvu", deserialize_with = "de_vec_null")]
    pub items: Vec<InvoiceItem>,

    #[serde(default, deserialize_with = "de_vec_null")]
    pub ttkhac: Vec<ExtraField>,
    #[serde(default, deserialize_with = "de_vec_null")]
    pub cttkhac: Vec<ExtraField>,
    #[serde(default, deserialize_with = "de_vec_null")]
    pub ttttkhac: Vec<ExtraField>,
    #[serde(default, deserialize_with = "de_vec_null")]
    pub nmttkhac: Vec<ExtraField>,
    #[serde(default, deserialize_with = "de_vec_null")]
    pub nbttkhac: Vec<ExtraField>,

    #[serde(default, deserialize_with = "de_string")]
    pub nbcks: String,
    #[serde(default, deserialize_with = "de_string")]
    pub provider: String,
    #[serde(default, alias = "providerLookupInfo", deserialize_with = "de_string")]
    pub provider_lookup_info: String,
    #[serde(default, alias = "providerLookupUrl", deserialize_with = "de_string")]
    pub provider_lookup_url: String,
    #[serde(default, alias = "lookupCode", deserialize_with = "de_string")]
    pub lookup_code: String,
    #[serde(default, deserialize_with = "de_string")]
    pub mccqt: String,
    #[serde(default, alias = "queryType", deserialize_with = "de_string")]
    pub query_type: String,
    #[serde(default, deserialize_with = "de_string")]
    pub gchu: String,
    #[serde(default, deserialize_with = "de_string")]
    pub gchdgoc: String,
    #[serde(default, deserialize_with = "de_opt_string", skip_serializing)]
    pub jwt: Option<String>,

    /// `Id` attribute on `<DLHDon Id="...">` (used by BKAV/VN-Invoice).
    #[serde(skip)]
    pub dlhdon_id: Option<String>,
    /// Raw XML when the invoice was parsed from XML.
    #[serde(skip)]
    pub xml: Option<String>,
}

impl Invoice {
    pub fn from_xml(xml: &str) -> crate::Result<Self> {
        crate::xml::parse_invoice_xml(xml)
    }

    pub fn from_xml_bytes(bytes: &[u8]) -> crate::Result<Self> {
        crate::xml::parse_invoice_xml_bytes(bytes)
    }

    pub fn from_json_str(json: &str) -> crate::Result<Self> {
        serde_json::from_str(json)
            .map_err(|e| crate::Error::UnexpectedResponse(format!("invalid invoice JSON: {e}")))
    }

    /// Provider/platform MST to use for provider detection (`msttcgp`, falling back to `tvandnkntt`).
    pub fn provider_mst(&self) -> &str {
        if !self.msttcgp.trim().is_empty() {
            self.msttcgp.trim()
        } else {
            self.tvandnkntt.trim()
        }
    }

    pub fn query_type(&self) -> &str {
        let q = self.query_type.trim();
        if q == "query" || q == "sco-query" {
            return q;
        }
        detect_query_type(&self.khhdon)
    }
}

/// Port of hddt `detectQueryType`: cash-register invoices have M at the type position.
pub fn detect_query_type(khhdon: &str) -> &'static str {
    let khhdon = khhdon.trim();
    if khhdon.chars().count() < 4 {
        return "query";
    }
    let chars: Vec<char> = khhdon.chars().collect();
    let is_prefixed_with_form_number = chars[0].is_ascii_digit();
    let type_char = if is_prefixed_with_form_number {
        chars.get(4).copied().unwrap_or(' ')
    } else {
        chars[3]
    };
    if type_char.eq_ignore_ascii_case(&'M') {
        "sco-query"
    } else {
        "query"
    }
}
