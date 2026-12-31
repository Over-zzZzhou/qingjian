// Local, in-process editor. The service only consumes the fixed binary prefix.
use std::{cell::RefCell, collections::BTreeMap, io::{Read, Write, Cursor}, path::{Path,PathBuf}, sync::Arc};
use image::{RgbaImage, Rgba, imageops::{self, FilterType}};
use base64::{Engine,engine::general_purpose::STANDARD};
use serde::{Deserialize,Serialize};

const START:usize=104970;
const MAX:usize=2*1024*1024;
const PNG:&str="data:image/png;base64,";
const ART:&[u8;68864]=include_bytes!("indicator.bin");
const COLORS:[[u32;4];2]=[[0x36e6ed,0xffe051,0x83e38f,0xff84ef],[0x00757b,0x955900,0x207332,0xa8228e]];

#[derive(Debug, Clone, Copy, Hash)]
pub(crate) enum Action {
    Expand, SelectSlot(usize), Preset(usize), Tone(usize), Sync, Color(usize), Picture(usize),
    Tint(u32), Channel(usize,u8), AcceptTint, CancelTint,
    Clear(usize), Reset, Undo, Redo, Import, Export, Apply, Reload,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub(crate) struct Scheme {
    pub preset:usize, pub tone:usize, pub sync:bool,
    draft:BTreeMap<String,Slot>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum Slot { Color{color:String}, Picture{src:String} }

fn path()->Result<PathBuf,String>{
    Ok(qingjian_platform::dirs::user_dir().ok_or("找不到青简用户目录")?.join("indicator.qji"))
}
fn read(p:&Path,max:usize)->Result<Vec<u8>,String>{
    let mut b=Vec::new();
    std::fs::File::open(p).and_then(|f|f.take((max+1) as u64).read_to_end(&mut b)).map_err(|e|e.to_string())?;
    if b.len()>max {return Err("文件过大".into())}
    Ok(b)
}
fn decode(data:&[u8],embedded:bool)->Result<RgbaImage,String>{
    let mut reader=image::ImageReader::new(Cursor::new(data)).with_guessed_format().map_err(|e|e.to_string())?;
    if embedded && reader.format()!=Some(image::ImageFormat::Png){return Err("方案内图片不是 PNG".into())}
    let mut limits=image::Limits::default();
    let side=if embedded{128}else{4096};
    limits.max_image_width=Some(side);
    limits.max_image_height=Some(side);
    limits.max_alloc=Some(128*1024*1024);
    reader.limits(limits);
    let img=reader.decode().map_err(|e|e.to_string())?.into_rgba8();
    if !img.pixels().any(|p|p[3]!=0){return Err("图片完全透明".into())}
    if embedded && img.dimensions()!=(128,128){return Err("方案图片应为 128 × 128".into())}
    Ok(img)
}
const IMAGE_MAX:usize=4*1024*1024;
fn validate_image_size(bytes:u64,w:u32,h:u32)->Result<(),String>{
    if bytes>IMAGE_MAX as u64 {
        return Err(format!("图片大小为 {bytes} 字节，单张上限 4 MiB（4194304 字节）"));
    }
    if w>4096 || h>4096 {
        return Err(format!("图片尺寸为 {w} × {h}，宽和高均不能超过 4096 像素"));
    }
    Ok(())
}
fn picture(p:&Path)->Result<Slot,String>{
    validate_image_size(std::fs::metadata(p).map_err(|e|e.to_string())?.len(),0,0)?;
    let data=read(p,IMAGE_MAX)?;
    let reader=image::ImageReader::new(Cursor::new(&data)).with_guessed_format().map_err(|e|e.to_string())?;
    if !matches!(reader.format(),Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)){
        return Err("请选择 PNG、JPEG 或 WebP 图片".into());
    }
    let (w,h)=reader.into_dimensions().map_err(|e|format!("无法读取图片尺寸，{e}"))?;
    validate_image_size(data.len() as u64,w,h)?;
    let img=decode(&data,false)?;
    let scale=128.0/img.width().max(img.height()) as f64;
    let size=|x:u32|((x as f64*scale).round() as u32).max(1);
    let img=imageops::resize(&img,size(img.width()),size(img.height()),FilterType::Lanczos3);
    let mut canvas=RgbaImage::new(128,128);
    imageops::overlay(&mut canvas,&img,((128-img.width())/2).into(),((128-img.height())/2).into());
    let mut png=Cursor::new(Vec::new());
    canvas.write_to(&mut png,image::ImageFormat::Png).map_err(|e|e.to_string())?;
    Ok(Slot::Picture{src:format!("{PNG}{}",STANDARD.encode(png.into_inner()))})
}
fn embedded(src:&str)->Result<RgbaImage,String>{
    let bytes=STANDARD.decode(src.strip_prefix(PNG).ok_or("图片格式错误")?).map_err(|e|e.to_string())?;
    decode(&bytes,true)
}
fn parse_color(s:&str)->Result<u32,String>{
    if s.len()!=7 || !s.starts_with('#') || !s[1..].bytes().all(|b|b.is_ascii_hexdigit()){return Err("颜色格式错误".into())}
    u32::from_str_radix(&s[1..],16).map_err(|e|e.to_string())
}
fn key(slot:usize)->String{
    if slot<8 {format!("{}-{}",slot/4,slot%4)}else{format!("{}-4",slot-8)}
}
impl Scheme {
    fn from_bytes(b:&[u8])->Result<Self,String>{
        if b.len()<=START || b.len()>MAX || &b[..8]!=b"QJIC0001" || b[9]>3{return Err("方案格式无效".into())}
        let s:Self=serde_json::from_slice(&b[START..]).map_err(|e|e.to_string())?;
        if s.preset>3 || s.tone>1 {return Err("配色或预设无效".into())}
        for (k,x) in &s.draft{
            let i=(0..10).find(|&i|key(i)==*k).ok_or("未知图标")?;
            match x{
                Slot::Picture{src}=>{embedded(src)?;}
                Slot::Color{color} if i<8=>{parse_color(color)?;}
                _=>return Err("品牌图标需要图片".into()),
            }
        }
        Ok(s)
    }
    fn current()->Result<Self,String>{
        let p=path()?;
        if !p.try_exists().map_err(|e|e.to_string())?{return Ok(Self::default())}
        Self::from_bytes(&read(&p,MAX)?)
    }
    fn source(&self,i:usize)->usize{
        if self.sync && i<8 {self.tone*4+i%4}else{i}
    }
    pub fn custom(&self,i:usize)->bool{self.draft.contains_key(&key(i))}
    pub fn color(&self,i:usize)->u32{
        if let Some(Slot::Color{color})=self.draft.get(&key(i)){return parse_color(color).unwrap_or_default()}
        if self.preset==0 {if i<4{0xffffff}else{0x161616}}else{COLORS[i/4][i%4]}
    }
    pub fn has_image(&self,i:usize)->bool{matches!(self.draft.get(&key(i)),Some(Slot::Picture{..}))}
    fn icon(&self,slot:usize,n:u32)->Result<RgbaImage,String>{
        let i=self.source(slot);
        if let Some(Slot::Picture{src})=self.draft.get(&key(i)){
            return Ok(imageops::resize(&embedded(src)?,n,n,FilterType::Lanczos3))
        }
        if i>=8 {
            let a=36096+16384*(i-8);
            return RgbaImage::from_raw(64,64,ART[a..a+16384].to_vec()).ok_or("品牌数据异常".into())
        }
        // Alpha planes per size: original text, rounded tile, centered glyph, outline.
        let count=(n*n) as usize;
        let a=(i%4)*9024+4*match n{16=>0,20=>256,24=>656,32=>1232,_=>return Err("尺寸错误".into())};
        let [_,r,g,b]=self.color(i).to_be_bytes();
        let mut img=RgbaImage::new(n,n);
        for (j,p) in img.pixels_mut().enumerate(){
            let m=|k:usize|ART[a+count*k+j];
            *p=match self.preset{
                0|1=>Rgba([r,g,b,m(0)]),
                2=>{
                    let ink=if i<4{23u32}else{255};
                    let t=m(2) as u32;
                    let mix=|v:u8|((v as u32*(255-t)+ink*t+127)/255) as u8;
                    Rgba([mix(r),mix(g),mix(b),m(1)])
                }
                _=>Rgba([r,g,b,m(3)]),
            }
        }
        Ok(img)
    }
    fn pack(&self)->Result<Vec<u8>,String>{
        let mut b=vec![0;START];
        b[..8].copy_from_slice(b"QJIC0001");
        for i in 0..10{
            if !self.custom(self.source(i)) && (i>=8 || (self.preset==0&&!self.sync)){continue}
            b[8+i/8]|=1<<(i%8);
            let (mut pos,sizes):(usize,&[u32])=if i<8{(10+i*9024,&[16,20,24,32])}else{(72202+(i-8)*16384,&[64])};
            for &n in sizes{
                let img=self.icon(i,n)?;
                if !img.pixels().any(|p|p[3]!=0){return Err(format!("图标在 {n} 像素下完全透明"))}
                for p in img.pixels(){
                    let [r,g,blue,a]=p.0;
                    let v=|c:u8|if i>=8{c}else{((c as u16*a as u16+127)/255) as u8};
                    b[pos..pos+4].copy_from_slice(&[v(blue),v(g),v(r),a]);pos+=4;
                }
            }
        }
        serde_json::to_writer(&mut b,self).map_err(|e|e.to_string())?;
        if b.len()>MAX{return Err("方案超过 2 MiB".into())}
        Ok(b)
    }
}
fn write(p:&Path,b:&[u8])->Result<(),String>{
    let tmp=p.with_file_name(format!(".indicator-{}-{}.tmp",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()));
    let mut f=std::fs::File::create_new(&tmp).map_err(|e|e.to_string())?;
    let done=f.write_all(b).and_then(|()|f.sync_all());drop(f);
    if let Err(e)=done.and_then(|()|std::fs::rename(&tmp,p)){
        let _=std::fs::remove_file(tmp);
        return Err(e.to_string())
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct State{
    initialized:bool,
    pub expanded:bool,
    pub selected:usize,
    before_color: Option<(usize, Scheme)>,
    pub scheme:Scheme,
    pub error:Option<String>,
    past:Vec<Scheme>,
    future:Vec<Scheme>,
    cache:BTreeMap<(usize,u32),Arc<bamboo_slip::Pixmap>>,
}
pub(crate) struct Editor(pub RefCell<State>);
impl Editor{
    pub fn load()->Self{Self(RefCell::new(State::default()))}
    fn active()->Self{
        let mut s=State::default();
        match Scheme::current(){Ok(x)=>s.scheme=x,Err(e)=>s.error=Some(e)}
        Self(RefCell::new(s))
    }
    pub fn update(&self,a:Action)->Result<&'static str,String>{
        use Action::*;
        {
            let mut s = self.0.borrow_mut();
            if let Some((slot,_)) = s.before_color.as_ref() {
                let i = *slot;
                match a {
                    Tint(_) | Channel(_,_) => {
                        let old = s.scheme.color(i);
                        let rgb = match a {
                            Tint(value) => value & 0xffffff,
                            Channel(c,v) if c<3 => {
                                let shift = 16-8*c;
                                (old & !(255u32<<shift)) | ((v as u32)<<shift)
                            }
                            _ => return Ok(""),
                        };
                        if old != rgb {
                            s.scheme.draft.insert(key(i),Slot::Color{color:format!("#{rgb:06x}")});
                            s.cache.clear();
                        }
                        return Ok("")
                    }
                    CancelTint | Color(_) | Expand | SelectSlot(_) | Tone(_) | Preset(_) | Sync | Undo => {
                        if let Some((_,before)) = s.before_color.take() {
                            s.scheme = before;
                            s.cache.clear();
                        }
                        if matches!(a,CancelTint | Color(_) | Undo) { return Ok("") }
                    }
                    AcceptTint | Apply | Export => {
                        if let Some((_,before)) = s.before_color.take() {
                            if !before.custom(i) || before.has_image(i) || before.color(i)!=s.scheme.color(i) {
                                if s.past.len()>=20 {s.past.remove(0);}
                                s.past.push(before);
                                s.future.clear();
                            }
                        }
                        if matches!(a,AcceptTint) {return Ok("颜色已确认，点击应用后生效。")}
                    }
                    _ => return Ok("请先确认或取消当前颜色。"),
                }
            } else if let Color(i) = a {
                if i>=8 || i!=s.scheme.tone*4+s.selected {return Ok("")}
                let before = s.scheme.clone();
                let rgb = before.color(i);
                s.before_color = Some((i,before));
                s.scheme.draft.insert(key(i),Slot::Color{color:format!("#{rgb:06x}")});
                s.cache.clear();
                return Ok("")
            }
        }
        if let SelectSlot(j) = a {
            // Navigation only: keep the active scheme, preview cache and history intact.
            if j < 4 { self.0.borrow_mut().selected = j; }
            return Ok("")
        }
        if matches!(a,Expand){
            let mut s=self.0.borrow_mut();
            if !s.expanded && !s.initialized{*s=Self::active().0.into_inner();s.initialized=true;}
            s.expanded=!s.expanded;
            return Ok("")
        }
        let mut next=self.0.borrow().scheme.clone();
        match a{
            Apply|Export=>{
                let active=path()?;
                if matches!(a,Export){
                    let Some(p)=rfd::FileDialog::new().add_filter("图标方案",&["qji"]).set_file_name("青简图标.qji").save_file() else{return Ok("")};
                    if p==active || (active.exists() && std::fs::canonicalize(&p).is_ok_and(|v|Some(v)==std::fs::canonicalize(&active).ok())){
                        return Err("请另选导出路径。更新当前方案请点应用。".into())
                    }
                    write(&p,&next.pack()?)?;
                    return Ok("已导出，正在使用的图标保持不变。")
                }
                if self.0.borrow().error.is_some(){return Err("原方案读取失败，请先备份并移走损坏文件，再重新读取。".into())}
                if let Some(parent)=active.parent(){std::fs::create_dir_all(parent).map_err(|e|e.to_string())?}
                write(&active,&next.pack()?)?;
                return Ok("已应用。若仍显示旧图标，请切换一次输入法或窗口。")
            }
            Reload=>{next=Scheme::current()?;self.0.borrow_mut().error=None;}
            Import=>{
                let Some(p)=rfd::FileDialog::new().add_filter("青简图标方案",&["qji"]).pick_file() else{return Ok("")};
                next=Scheme::from_bytes(&read(&p,MAX)?)?;
            }
            Undo|Redo=>{
                let mut s=self.0.borrow_mut();
                if matches!(a,Undo){
                    if let Some(x)=s.past.pop(){s.future.push(next);s.scheme=x;}
                }else if let Some(x)=s.future.pop(){s.past.push(next);s.scheme=x;}
                s.cache.clear();
                return Ok("已更新预览，点击应用后生效。")
            }
            Reset=>next=Scheme::default(),
            Preset(i) if i<4=>next.preset=i,
            Tone(t) if t<2&&!next.sync=>next.tone=t,
            Sync=>next.sync=!next.sync,
            Clear(i) if i<10=>{next.draft.remove(&key(i));}
            Picture(i) if i<10=>{
                let Some(p)=rfd::FileDialog::new()
                    .set_title("导入图标 · PNG / JPEG / WebP · 单张 ≤ 4 MiB · 宽高均 ≤ 4096 像素")
                    .add_filter("图片 (PNG, JPEG, WebP)",&["png","jpg","jpeg","webp"]).pick_file() else{return Ok("")};
                next.draft.insert(key(i),picture(&p)?);
            }
            _=>return Ok(""),
        }
        let mut s=self.0.borrow_mut();
        let last=std::mem::replace(&mut s.scheme,next);
        if s.past.len()>=20{s.past.remove(0);}
        s.past.push(last);s.future.clear();s.cache.clear();
        Ok("已更新预览，点击应用后生效。")
    }
}
impl State{
    pub fn picking(&self)->bool {self.before_color.is_some()}
    pub fn disabled(&self,a:Action)->bool{
        if self.picking() && matches!(a,Action::Picture(_)|Action::Clear(_)|Action::Import|Action::Reset|Action::Reload|Action::Undo|Action::Redo) {
            return true
        }
        match a{
            Action::Undo=>self.past.is_empty(),
            Action::Redo=>self.future.is_empty(),
            Action::Clear(i)=>!self.scheme.custom(i),
            Action::Apply=>self.error.is_some(),
            _=>false,
        }
    }
    pub fn preview(&mut self,t:usize,n:u32)->Option<Arc<bamboo_slip::Pixmap>>{
        if let Some(p)=self.cache.get(&(t,n)){return Some(p.clone())}
        let mut pix=bamboo_slip::Pixmap::new(n*11,n*2)?;
        let bg=if t==0{32u32}else{237};
        for p in pix.data_mut().chunks_exact_mut(4){p.copy_from_slice(&[bg as u8,bg as u8,bg as u8,255])}
        for j in 0..5 {
            let icon=if j<4 {self.scheme.icon(4*t+j,32)}else{self.scheme.icon(8+t,64)}.ok()?;
            let img=imageops::resize(&icon,n,n,FilterType::Triangle);
            for (x,y,p) in img.enumerate_pixels(){
                let k=4*(((y+n/2)*11*n)+(1+j as u32*2)*n+x) as usize;
                let a=p[3] as u32;
                for c in 0..3{pix.data_mut()[k+c]=((p[c] as u32*a+bg*(255-a)+127)/255) as u8;}
            }
        }
        let p=Arc::new(pix);self.cache.insert((t,n),p.clone());Some(p)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn import_limits_are_inclusive(){
        assert!(validate_image_size(4194304,4096,4096).is_ok());
        assert!(validate_image_size(4194305,1,1).unwrap_err().contains("4 MiB"));
        assert!(validate_image_size(1,4097,128).unwrap_err().contains("4097"));
        assert!(validate_image_size(1,32,4097).unwrap_err().contains("4097"));
    }
    #[test]
    fn legacy_roundtrip(){
        if let Some(p)=std::env::var_os("QJ_ICON_TEST_FILE"){
            let b=std::fs::read(p).unwrap();
            let out=Scheme::from_bytes(&b).unwrap().pack().unwrap();
            assert!(out[..START]==b[..START],"legacy pixel mismatch");
        }
        let mut s=Scheme::default();
        for preset in 0..4{
            for tone in 0..2{
                for sync in [false,true]{
                    s.preset=preset;s.tone=tone;s.sync=sync;
                    let b=s.pack().unwrap();
                    assert_eq!(b[8],if preset==0&&!sync{0}else{255});
                    if sync{assert!(b[10..36106]==b[36106..72202]);}
                    assert!(Scheme::from_bytes(&b).unwrap().pack().unwrap()==b);
                    for px in b[10..72202].chunks_exact(4){assert!(px[..3].iter().all(|v|*v<=px[3]));}
                }
            }
        }
    }
    #[test]
    fn brand_and_preview(){
        let mut s=State::default();
        let mut png=Cursor::new(Vec::new());
        RgbaImage::from_pixel(128,128,Rgba([17,34,51,255])).write_to(&mut png,image::ImageFormat::Png).unwrap();
        s.scheme.draft.insert(key(9),Slot::Picture{src:format!("{PNG}{}",STANDARD.encode(png.into_inner()))});
        s.scheme.sync=true;
        let b=s.scheme.pack().unwrap();
        assert_eq!(b[9],2);
        assert_eq!(&b[88586..88590],&[51,34,17,255]);
        assert!(Scheme::from_bytes(&b).is_ok());
        for t in 0..2{assert_eq!(s.preview(t,20).unwrap().width(),220);}
    }
    #[test]
    fn inline_color_cancel_and_history(){
        use Action::*;
        let e=Editor::load();
        let initial=e.0.borrow().scheme.pack().unwrap();
        e.update(Color(0)).unwrap();
        e.update(Tint(0x411f1f)).unwrap();
        e.update(Channel(1,128)).unwrap();
        assert_eq!(e.0.borrow().scheme.color(0),0x41801f);
        e.update(CancelTint).unwrap();
        assert!(e.0.borrow().scheme.pack().unwrap()==initial);
        assert!(e.0.borrow().past.is_empty());
        e.update(Color(0)).unwrap();
        for v in 0..=255 {e.update(Channel(2,v)).unwrap();}
        e.update(Tint(0x3377aa)).unwrap();
        e.update(AcceptTint).unwrap();
        assert_eq!(e.0.borrow().past.len(),1);
        e.update(Undo).unwrap();
        assert!(e.0.borrow().scheme.pack().unwrap()==initial);
        e.update(Redo).unwrap();
        assert_eq!(e.0.borrow().scheme.color(0),0x3377aa);
        e.update(Color(0)).unwrap();
        e.update(Tint(0)).unwrap();
        e.update(SelectSlot(1)).unwrap();
        assert_eq!(e.0.borrow().scheme.color(0),0x3377aa);
        assert!(!e.0.borrow().picking());
    }
    #[test]
    fn selection_is_not_an_edit(){
        let e = Editor::load();
        for j in 0..4 {
            e.update(Action::SelectSlot(j)).unwrap();
            let s = e.0.borrow();
            assert_eq!(s.selected,j);
            assert!(s.past.is_empty() && s.future.is_empty());
            assert_eq!(s.scheme.pack().unwrap()[8..10], [0,0]);
        }
        e.update(Action::SelectSlot(4)).unwrap();
        assert_eq!(e.0.borrow().selected,3);
    }
    #[test]
    fn history_and_invalid(){
        let e=Editor::load();
        e.update(Action::Preset(2)).unwrap();
        e.update(Action::Reset).unwrap();
        e.update(Action::Undo).unwrap();
        assert_eq!(e.0.borrow().scheme.preset,2);
        e.update(Action::Redo).unwrap();
        assert_eq!(e.0.borrow().scheme.preset,0);
        assert!(Scheme::from_bytes(b"bad").is_err());
        let mut b=Scheme::default().pack().unwrap();
        b.truncate(START);
        b.extend_from_slice(br##"{"preset":0,"sync":false,"tone":0,"draft":{"1-4":{"color":"#aaaaaa"}}}"##);
        assert!(Scheme::from_bytes(&b).is_err());
    }
}
