//! Local-only artifact receipts and explicitly bounded relocation. No file is
//! moved, uploaded, opened by a handler or assigned to a cleanup task here.
use super::{check, field, metadata, published_file, roots, rows};
use crate::delegation::hash;
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs, io::Read, path::Path};

const MAX_RECEIPTS: usize = 4096;
const MAX_RECORD: usize = 16 * 1024;
const MAX_HASH: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 512;
const CHANGED: &str = "交付收据或文件已变化，请重新盘点核对";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Evidence {
    identity: String,
    size: u64,
    modified: String,
    #[serde(default)]
    digest: Option<String>,
}
impl Evidence {
    fn same_metadata(&self, other: &Self) -> bool {
        self.identity == other.identity && self.size == other.size && self.modified == other.modified
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Located {
    path: String,
    verified: bool,
    observed: Evidence,
}
#[derive(Clone, Serialize, Deserialize)]
struct Receipt {
    row: Value,
    #[serde(default)]
    project: String,
    evidence: Option<Evidence>,
    location: Option<Located>,
}
impl Receipt {
    fn id(&self) -> &str {
        field(&self.row, "id")
    }
    fn original(&self) -> &str {
        field(&self.row, "path")
    }
    fn token(&self) -> String {
        hash(json!(self))
    }
    fn current(&self) -> &str {
        self.location.as_ref().map_or(self.original(), |l| &l.path)
    }
}

fn observe(path: &str) -> Option<Evidence> {
    let (size, modified) = metadata(path)?;
    let modified = modified?;
    let (identity, linked) = check::identity(path)?;
    if linked || metadata(path)? != (size, Some(modified.clone()))
        || check::identity(path)? != (identity.clone(), false) {
        return None;
    }
    Some(Evidence { identity, size, modified, digest: None })
}

// The file must be a regular local non-linked file, witnessed before and after
// the read and on the held handle. No contents are retained.
fn fingerprint(path: &str, expected: &Evidence, budget: &mut u64) -> Result<Evidence> {
    ensure!(expected.size <= *budget && expected.size <= MAX_HASH, "本次指纹读取超出 256 MiB 预算");
    *budget -= expected.size;
    let first = observe(path).context(CHANGED)?;
    ensure!(expected.same_metadata(&first), CHANGED);
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).share_mode(1);
    }
    #[cfg(target_os="macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(path).context("文件不可读或正被占用")?;
    let before = file.metadata()?;
    ensure!(before.is_file() && before.len() == first.size
        && check::opened_identity(&file) == Some((first.identity.clone(), false)), CHANGED);
    let mut digest = Sha256::new();
    let n = std::io::copy(&mut (&mut file).take(first.size + 1), &mut digest)?;
    let after = file.metadata()?;
    ensure!(n == first.size && after.len() == before.len()
        && after.modified()? == before.modified()?
        && check::opened_identity(&file) == Some((first.identity.clone(), false))
        && observe(path).is_some_and(|x| first.same_metadata(&x)), CHANGED);
    Ok(Evidence {digest: Some(format!("{:x}", digest.finalize())), ..first})
}

fn eligible(row: &Value) -> bool {
    row["kind"] == "output" && !field(row,"id").is_empty()
        && published_file(field(row,"path")).as_deref() == Some(field(row,"path"))
        && rows(&row["sources"]).iter().any(|s| {
            !field(s,"agent").is_empty() && (!field(s,"session").is_empty() || !field(s,"task").is_empty())
        })
}
fn valid_receipt(r: &Receipt, id: &str) -> bool {
    r.id() == id && eligible(&r.row) && id.starts_with("file-")
}
fn read(c: &Connection, id: &str) -> Result<Option<Receipt>> {
    let raw: Option<String> = c.query_row(
        "SELECT record FROM artifact_receipts_v1 WHERE id=?1", [id], |r| r.get(0)
    ).optional()?;
    raw.map(|s| {
        ensure!(s.len() <= MAX_RECORD, "交付收据超过本机记录限制");
        let r: Receipt = serde_json::from_str(&s)?;
        ensure!(valid_receipt(&r,id), "交付收据无效");
        Ok(r)
    }).transpose()
}
fn save(c: &Connection, r: &Receipt, previous: &str) -> Result<()> {
    let raw = serde_json::to_string(r)?;
    ensure!(raw.len() <= MAX_RECORD, "交付收据超过本机记录限制");
    ensure!(c.execute("UPDATE artifact_receipts_v1 SET record=?1 WHERE id=?2 AND record=?3",
        params![raw,r.id(),previous])? == 1, CHANGED);
    Ok(())
}

fn row_for(r: &Receipt) -> Value {
    let mut row = r.row.clone();
    let path = r.current();
    let expected = r.location.as_ref().map(|l| &l.observed).or(r.evidence.as_ref());
    let actual = observe(path);
    // A receipt first indexed while missing cannot become verified simply
    // because an unrelated file appeared under the same name later.
    let same = if let Some(expected) = expected {
        actual.as_ref().is_some_and(|a| expected.same_metadata(a))
    } else {
        r.row["exists"] == true && r.location.is_none() && actual.is_some()
            && actual.as_ref().is_some_and(|a| r.row["size"].as_u64() == Some(a.size)
                && field(&r.row,"modified_at")==a.modified)
    };
    row["path"] = json!(path);
    row["original_path"] = json!(r.original());
    row["receipt"] = json!(r.token());
    row["receipt_project"] = json!(r.project);
    row["receipt_fingerprint"] = json!(r.evidence.as_ref().is_some_and(|e| e.digest.is_some()));
    row["receipt_can_hash"] = json!(same && r.location.is_none());
    row["relocated"] = json!(r.location.is_some());
    row["relocation_verified"] = json!(r.location.as_ref().is_some_and(|l| l.verified));
    row["exists"] = json!(same);
    if same {
        if let Some(a) = actual {
            row["size"] = json!(a.size);
            row["modified_at"] = json!(a.modified);
        }
    } else {
        row["size"] = expected.map_or(Value::Null, |e| json!(e.size));
        row["modified_at"] = expected.map_or(Value::Null, |e| json!(e.modified));
        row["candidate"] = json!(false);
    }
    row
}

// Only invoked for the desktop's artifact inventory. Initial receipt captures
// bounded metadata, never content. Records are not part of Hub state.
pub(super) fn overlay(c: &Connection, snapshot: &mut Value, state: &Value, capture: bool) -> Result<()> {
    let mut records = HashMap::<String, Receipt>::new();
    let mut q = c.prepare("SELECT id,record FROM artifact_receipts_v1 ORDER BY id LIMIT ?1")?;
    let entries = q.query_map([MAX_RECEIPTS as i64], |r| {
        Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?))
    })?;
    for entry in entries {
        let (id, raw) = entry?;
        ensure!(raw.len() <= MAX_RECORD, "交付收据超过本机记录限制");
        let r: Receipt = serde_json::from_str(&raw)?;
        ensure!(valid_receipt(&r,&id), "交付收据无效");
        records.insert(id,r);
    }
    drop(q);
    let list = snapshot["items"].as_array_mut().context("缺少文件索引")?;
    let mut added = 0;
    let mut incomplete = false;
    for row in list.iter_mut() {
        let id = field(row,"id").to_owned();
        if let Some(r) = records.remove(&id) {
            *row = row_for(&r);
            continue;
        }
        if !capture || !eligible(row) {
            continue;
        }
        if added >= 256 {
            incomplete = true;
            continue;
        }
        let count: i64 = c.query_row("SELECT count(*) FROM artifact_receipts_v1", [], |r|r.get(0))?;
        if count >= MAX_RECEIPTS as i64 {
            incomplete = true;
            continue;
        }
        let path = field(row,"path");
        let evidence = (row["exists"] == true).then(|| observe(path)).flatten()
            .filter(|e| row["size"].as_u64() == Some(e.size) && field(row,"modified_at")==e.modified);
        let project = rows(&row["sources"]).iter().find_map(|s| {
            rows(&state["sessions"]).iter().find(|r| r["agent"]==s["agent"] && r["id"]==s["session"])
                .map(|r| crate::delegation::workspace_label(field(r,"workspace")).to_owned())
        }).unwrap_or_default();
        let record = Receipt {row:row.clone(),project,evidence,location:None};
        let raw=serde_json::to_string(&record)?;
        if raw.len() > MAX_RECORD {
            incomplete=true;
            continue;
        }
        ensure!(c.execute("INSERT OR IGNORE INTO artifact_receipts_v1 VALUES(?1,?2)",
            params![id,raw])? == 1, CHANGED);
        added+=1;
        *row=row_for(&record);
    }
    // Even when the originating adapter rolls out of its recent window, keep
    // original path and source attribution with its stable original receipt ID.
    let mut old=records.into_iter().collect::<Vec<_>>();
    old.sort_by(|(a,_),(b,_)|a.cmp(b));
    list.extend(old.iter().map(|(_,r)|row_for(r)));
    if incomplete {
        snapshot["truncated"]=json!(true);
        if let Some(partial)=snapshot["partial"].as_array_mut(){
            partial.push(json!("交付收据记录预算"));
        }
    }
    Ok(())
}

fn expected(c: &Connection, p: &Value) -> Result<Receipt> {
    let receipt = read(c,field(p,"id"))?.context("找不到原始交付收据，请重新盘点")?;
    ensure!(receipt.token()==field(p,"receipt"),CHANGED);
    Ok(receipt)
}
fn persist(c: &Connection, previous: &Receipt, after: &Receipt) -> Result<()> {
    save(c,after,&serde_json::to_string(previous)?)
}
pub(super) fn save_proof(c: &Connection, p: &Value) -> Result<Value> {
    let old=expected(c,p)?;
    ensure!(old.location.is_none() && row_for(&old)["receipt_can_hash"]==true,
        "只能核验仍在原始位置的文件，已迁移的文件不能追认成旧指纹");
    let before=observe(old.original()).context(CHANGED)?;
    if let Some(e)=&old.evidence {
        ensure!(e.same_metadata(&before),CHANGED);
    }
    let mut budget=MAX_HASH;
    let mut new=old.clone();
    new.evidence=Some(fingerprint(old.original(),&before,&mut budget)?);
    persist(c,&old,&new)?;
    Ok(json!({"message":"已保存本机定位指纹（SHA256、大小和文件身份）"}))
}

fn safe_file(raw: &str, demo: Option<&str>) -> Result<String> {
    let path=published_file(raw).context("请指定普通本机绝对路径")?;
    let parent=Path::new(&path).parent().context("缺少目录")?;
    ensure!(roots::relocation_folder(parent,demo), "请选择普通、安全的本机文件目录");
    ensure!(metadata(&path).is_some(), "指定文件不存在或不是普通本机文件");
    Ok(path)
}

#[derive(Clone, Serialize)]
struct Match {
    path: String,
    verified: bool,
    observed: Evidence,
}
fn candidate(receipt: &Receipt, path: &str, demo: Option<&str>,
    budget: &mut u64, manual: bool) -> Result<Option<Match>> {
    let path=safe_file(path,demo)?;
    let observed=observe(&path).context("文件身份无法核实（可能存在硬链接、占用或变化）")?;
    let Some(old)=receipt.evidence.as_ref() else {
        return Ok(manual.then_some(Match{path,verified:false,observed}));
    };
    if old.size != observed.size {
        return Ok(None);
    }
    if let Some(digest)=&old.digest {
        let observed=fingerprint(&path,&observed,budget)?;
        return Ok((observed.digest.as_ref()==Some(digest)).then_some(Match{path,verified:true,observed}));
    }
    if old.same_metadata(&observed) {
        return Ok(Some(Match{path,verified:true,observed}));
    }
    // Same-size/name or cross-volume file IDs are not content evidence.
    // An explicit manual choice can only be an unverified pointer when the
    // old receipt has no digest. Do not claim a match.
    if manual && old.identity.split(':').next()!=observed.identity.split(':').next() {
        return Ok(Some(Match{path,verified:false,observed}));
    }
    Ok(None)
}

fn scan(receipt:&Receipt, dir:&Path,demo:Option<&str>,mut entries:usize,mut budget:u64)->Result<Match>{
    ensure!(receipt.evidence.is_some(), "旧收据没有强证据，只能明确选择单个文件并标记未核实");
    ensure!(roots::relocation_folder(dir,demo), "请选择普通本机目录，不可选择卷根、系统或链接目录");
    let mut queue=vec![(dir.to_owned(),0)];
    let mut hits=Vec::new();
    let old=receipt.evidence.as_ref().unwrap();
    while let Some((folder,depth))=queue.pop(){
        ensure!(roots::relocation_folder(&folder,demo),"目录已变化或无法安全访问");
        for entry in fs::read_dir(&folder)? {
            ensure!(entries>0,"目录定位已达条目预算，未确认唯一结果，请缩小目录");
            entries-=1;
            let entry=entry?;
            let name=entry.file_name();
            let Some(name)=name.to_str() else{continue};
            if !roots::relocation_name(name){continue}
            let kind=entry.file_type()?;
            let path=entry.path();
            if kind.is_dir(){
                ensure!(depth<2,"目录定位超出两层预算，请选择更具体的目录");
                ensure!(roots::relocation_folder(&path,demo),"发现不安全目录或联接，未确认唯一结果");
                queue.push((path,depth+1));
            }else if kind.is_file(){
                let Some(raw)=path.to_str() else{continue};
                let Some((size,_))=metadata(raw) else{bail!("文件无法安全核实，请缩小目录")};
                if size!=old.size{continue}
                if let Some(hit)=candidate(receipt,raw,demo,&mut budget,false)?{
                    if hit.verified{hits.push(hit)}
                    ensure!(hits.len()<=1,"存在多个强匹配，必须人工缩小范围或选择文件");
                }
            }else if kind.is_symlink(){bail!("目录中有链接，未确认唯一结果，请选择普通目录")}
        }
    }
    hits.pop().context("未找到唯一强匹配。旧收据保留，请换明确目录或人工核对")
}

fn locate(receipt:&Receipt, raw:&str,mode:&str,demo:Option<&str>)->Result<Match>{
    ensure!(row_for(receipt)["exists"]!=true,"当前定位仍可用，请先核对原文件");
    let mut budget=MAX_HASH;
    match mode {
        "file"=>candidate(receipt,raw,demo,&mut budget,true)?
            .context("所选文件与已记录证据不同，未变更旧收据"),
        "directory"=>{
            let path=published_file(raw).context("请填写本机绝对目录")?;
            scan(receipt,Path::new(&path),demo,MAX_ENTRIES,MAX_HASH)
        }
        _=>bail!("请选择单文件或目录")
    }
}
fn preview_token(receipt:&Receipt,found:&Match,raw:&str,mode:&str)->String{
    hash(json!([receipt.token(),found,raw,mode]))
}
pub(super) fn preview(c:&Connection,p:&Value,demo:Option<&str>)->Result<Value>{
    let receipt=expected(c,p)?;
    let raw=field(p,"path");
    let mode=field(p,"mode");
    let found=locate(&receipt,raw,mode,demo)?;
    Ok(json!({
        "id":receipt.id(),"receipt":receipt.token(),"path":raw,"mode":mode,
        "candidate":found.path,"original":receipt.original(),"verified":found.verified,
        "proof":preview_token(&receipt,&found,raw,mode),
        "method":if !found.verified{"人工指定，未核实"}
        else if found.observed.digest.is_some(){"SHA256 与大小一致"}else{"同卷文件身份、大小与修改时间一致"}
    }))
}
pub(super) fn confirm(c:&Connection,p:&Value,demo:Option<&str>)->Result<Value>{
    let old=expected(c,p)?;
    let raw=field(p,"path");
    let mode=field(p,"mode");
    let found=locate(&old,raw,mode,demo)?;
    ensure!(field(p,"proof")==preview_token(&old,&found,raw,mode)
        && field(p,"candidate")==found.path && p["verified"].as_bool()==Some(found.verified),CHANGED);
    let mut new=old.clone();
    new.location=Some(Located{path:found.path,verified:found.verified,observed:found.observed});
    persist(c,&old,&new)?;
    Ok(json!({"message":if found.verified{"已确认同一收据的新位置，原引用保留"}else{"已记录人工指定位置（未核实），原引用保留"}}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(windows,target_os="macos"))]
    #[test]
    fn relocation_preserves_receipt_and_limits_proof() -> Result<()> {
        let temp=std::env::temp_dir();
        #[cfg(target_os="macos")] let temp=temp.canonicalize()?;
        let root=temp.join(format!("trellis-relocate-{}",uuid::Uuid::new_v4()));
        fs::create_dir(&root)?;
        let old=root.join("original.pdf");
        fs::write(&old,b"synthetic delivery")?;
        let normalized=published_file(old.to_str().unwrap()).unwrap();
        let (size,modified)=metadata(&normalized).unwrap();
        let id="file-0123456789abcdef";
        let input=json!({"id":id,"path":normalized,"name":"original.pdf","kind":"output","reason":"receipt","size":size,"modified_at":modified,"exists":true,
            "sources":[{"agent":"codex","id":"s","session":"s","task":"","kind":"session","title":"交付"}]});
        let c=crate::local::in_memory()?;
        let mut snap=json!({"items":[input],"partial":[]});
        overlay(&c,&mut snap,&json!({}),true)?;
        let token=field(&snap["items"][0],"receipt").to_owned();
        save_proof(&c,&json!({"id":id,"receipt":token}))?;
        let before=read(&c,id)?.unwrap();
        assert!(before.evidence.as_ref().unwrap().digest.is_some());
        let moved=root.join("moved.pdf");
        fs::rename(&old,&moved)?;
        let wrong=root.join("original-copy.pdf");
        fs::write(&wrong,b"synthetic changed!")?;
        let demo=Some(temp.to_str().unwrap());
        let moved=published_file(moved.to_str().unwrap()).unwrap();
        let wrong=published_file(wrong.to_str().unwrap()).unwrap();
        let root_text=root.to_str().unwrap().trim_start_matches(r"\\?\");
        let old_view=row_for(&before);
        assert_eq!(old_view["exists"],false);
        assert_eq!(old_view["original_path"],before.original());
        assert_eq!(old_view["id"],id);
        // No filename guessing; identity/digest only.
        assert!(locate(&before,&wrong,"file",demo).is_err());
        assert!(scan(&before,&root,demo,1,MAX_HASH).is_err());
        assert!(scan(&before,&root,demo,MAX_ENTRIES,0).is_err());
        let duplicate=root.join("duplicate.pdf");
        fs::write(&duplicate,b"synthetic delivery")?;
        assert!(scan(&before,&root,demo,MAX_ENTRIES,MAX_HASH).is_err());
        fs::remove_file(&duplicate)?;
        let chosen=scan(&before,&root,demo,MAX_ENTRIES,MAX_HASH)?;
        assert_eq!(chosen.path,moved);
        assert!(chosen.verified);
        let mut same_volume=before.clone();
        same_volume.evidence.as_mut().unwrap().digest=None;
        assert!(locate(&same_volume,&moved,"file",demo)?.verified);
        // An explicitly chosen directory outside the authorized demo root is rejected.
        assert!(scan(&before,&temp,demo,MAX_ENTRIES,MAX_HASH).is_err());
        let mut other=before.clone();
        other.evidence.as_mut().unwrap().identity="other:0:0".into();
        assert!(locate(&other,&moved,"file",demo)?.verified);
        other.evidence.as_mut().unwrap().digest=None;
        assert!(!locate(&other,&moved,"file",demo)?.verified);
        assert!(scan(&other,&root,demo,MAX_ENTRIES,MAX_HASH).is_err());
        other.evidence=None;
        assert!(!locate(&other,&moved,"file",demo)?.verified);
        assert!(scan(&other,&root,demo,MAX_ENTRIES,MAX_HASH).is_err());
        let input=json!({"id":id,"receipt":before.token(),"path":moved,"mode":"file"});
        let approved=preview(&c,&input,demo)?;
        let mut stale=approved.clone();
        stale["proof"]=json!("bad");
        assert!(confirm(&c,&stale,demo).is_err());
        assert!(read(&c,id)?.unwrap().location.is_none());
        confirm(&c,&approved,demo)?;
        let saved=read(&c,id)?.unwrap();
        let mut snap=json!({"items":[],"partial":[]});
        overlay(&c,&mut snap,&json!({}),false)?;
        let row=&snap["items"][0];
        assert_eq!(row["id"],id);
        assert_eq!(row["original_path"],before.original());
        assert_eq!(row["path"],moved);
        assert_eq!(row["exists"],true);
        assert_eq!(row["relocation_verified"],true);
        assert_eq!(row["sources"],before.row["sources"]);
        assert_eq!(saved.row,before.row);
        assert!(locate(&other,&format!("{root_text}/../missing.pdf"),"file",demo).is_err());
        fs::remove_file(&moved)?;
        fs::remove_file(&wrong)?;
        fs::remove_dir(&root)?;
        Ok(())
    }
}
