//! Just enough JSON writing for the feed to the panel extension (no serde: keeps the binary small).
use std::fmt::Write;

pub struct Json(pub String);

impl Json {
    pub fn new() -> Json { Json(String::with_capacity(4096)) }
    fn sep(&mut self) {
        if !matches!(self.0.chars().last(), None | Some('{') | Some('[') | Some(':')) { self.0.push(','); }
    }
    pub fn obj(&mut self) -> &mut Self { self.sep(); self.0.push('{'); self }
    pub fn end_obj(&mut self) -> &mut Self { self.0.push('}'); self }
    pub fn arr(&mut self) -> &mut Self { self.sep(); self.0.push('['); self }
    pub fn end_arr(&mut self) -> &mut Self { self.0.push(']'); self }
    pub fn key(&mut self, k: &str) -> &mut Self { self.sep(); self.esc(k); self.0.push(':'); self }
    pub fn str(&mut self, s: &str) -> &mut Self { self.sep(); self.esc(s); self }
    pub fn num(&mut self, v: f64) -> &mut Self {
        self.sep();
        if !v.is_finite() { self.0.push('0'); }
        else if v.fract() == 0.0 && v.abs() < 1e15 { let _ = write!(self.0, "{}", v as i64); }
        else { let _ = write!(self.0, "{:.3}", v); let t = self.0.trim_end_matches('0').trim_end_matches('.').len(); self.0.truncate(t); }
        self
    }
    pub fn int(&mut self, v: i64) -> &mut Self { self.sep(); let _ = write!(self.0, "{v}"); self }
    pub fn bool(&mut self, v: bool) -> &mut Self { self.sep(); self.0.push_str(if v { "true" } else { "false" }); self }
    pub fn null(&mut self) -> &mut Self { self.sep(); self.0.push_str("null"); self }
    pub fn kv_str(&mut self, k: &str, v: &str) -> &mut Self { self.key(k).str(v) }
    pub fn kv_num(&mut self, k: &str, v: f64) -> &mut Self { self.key(k).num(v) }
    pub fn kv_int(&mut self, k: &str, v: i64) -> &mut Self { self.key(k).int(v) }
    pub fn kv_bool(&mut self, k: &str, v: bool) -> &mut Self { self.key(k).bool(v) }
    fn esc(&mut self, s: &str) {
        self.0.push('"');
        for c in s.chars() {
            match c {
                '"' => self.0.push_str("\\\""),
                '\\' => self.0.push_str("\\\\"),
                '\n' => self.0.push_str("\\n"),
                c if (c as u32) < 0x20 => { let _ = write!(self.0, "\\u{:04x}", c as u32); }
                c => self.0.push(c),
            }
        }
        self.0.push('"');
    }
}

#[cfg(test)]
mod tests {
    use super::Json;
    #[test]
    fn shapes() {
        let mut j = Json::new();
        j.obj().kv_str("k", "a\"b").key("v").arr().num(1.0).num(2.5).num(0.125).end_arr().key("n").null().end_obj();
        assert_eq!(j.0, r#"{"k":"a\"b","v":[1,2.5,0.125],"n":null}"#);
    }
    #[test]
    fn near_whole_numbers_stay_valid_json() {
        // 0.9998 rounds to "1.000"; trimming only zeros left "1.", which JSON.parse rejects.
        let mut j = Json::new();
        j.arr().num(0.9998).num(2.0001).num(-0.0001).num(10.5).end_arr();
        assert_eq!(j.0, "[1,2,-0,10.5]");
    }
}
