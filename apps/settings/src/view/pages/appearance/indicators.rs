use super::*;
use crate::indicator::{Action,Editor,State};
use crate::view::parts::controls::{dropdown,switch};
use bamboo_slip::{Visual,Segmented,taffy::{Style,FlexDirection,FlexWrap,AlignItems}};

fn line(ui:&mut Ui<Message>,page:&Page,nodes:&[NodeId])->Result<NodeId,RenderError>{
    ui.scene().node(Style{
        flex_direction:FlexDirection::Row,
        align_items:AlignItems::CENTER,
        flex_wrap:FlexWrap::Wrap,
        gap:page.gap(8.0),
        ..Style::default()
    },Visual::Group,nodes)
}

fn buttons(ui:&mut Ui<Message>,page:&Page,s:&State,items:&[(&str,Action)])->Result<NodeId,RenderError>{
    let mut nodes=Vec::new();
    for &(title,a) in items{
        let b=Button::new(title).disabled(s.disabled(a));
        let b=if matches!(a,Action::Apply|Action::AcceptTint){b.primary()}else{b};
        nodes.push(b.build(ui,&page.theme,("indicator",a),Message::LocalIndicator(a))?);
    }
    ui.scene().node(Style{flex_direction:FlexDirection::Row,flex_wrap:FlexWrap::Wrap,gap:page.gap(6.0),..Style::default()},Visual::Group,&nodes)
}

fn palette(ui:&mut Ui<Message>,page:&Page,s:&State,rgb:u32)->Result<NodeId,RenderError>{
    use bamboo_slip::{Interact, Pixmap, Slider};
    use std::sync::Arc;
    use Action::*;
    let theme = &page.theme;
    let mut parts = Vec::new();
    let side = page.px(23.0).round().clamp(12.0,96.0) as u32;
    let colors = [
        0x171717u32,0x666666,0xbcbcbc,0xffffff,0xe63946,0xff8540,
        0xffdf42,0x83e38f,0x208443,0x00757b,0x36e6ed,0x168afa,0x6756df,0xb653dc,0xff84ef,
    ];
    if let Some(mut sample) = Pixmap::new(side*2,side) {
        let [_,r,g,b] = rgb.to_be_bytes();
        for (k,px) in sample.data_mut().chunks_exact_mut(4).enumerate() {
            let x=k as u32%(side*2);
            let y=k as u32/(side*2);
            let border = x==0 || x+1==side*2 || y==0 || y+1==side;
            let color=if border {[128,128,128,255]} else {[r,g,b,255]};
            px.copy_from_slice(&color);
        }
        parts.push(themes::picture(ui,Arc::new(sample))?);
    }
    for (j,hex) in colors.into_iter().enumerate(){
        if let Some(mut pix) = Pixmap::new(side,side){
            let [_,r,g,b] = hex.to_be_bytes();
            for (k,px) in pix.data_mut().chunks_exact_mut(4).enumerate(){
                let x=k as u32%side;
                let y=k as u32/side;
                let edge=x.min(y).min(side-1-x).min(side-1-y);
                let c=if edge==0 {[132,132,132,255]}
                    else if hex==rgb && edge<=side/8 {
                        if r as u32+g as u32+b as u32>382 {[0,0,0,255]}else{[255;4]}
                    }else{[r,g,b,255]};
                px.copy_from_slice(&c);
            }
            let tile=themes::picture(ui,Arc::new(pix))?;
            let key=ui.key(("indicator-swatch",j));
            ui.interact(tile,key,Interact::new().on_click(Message::LocalIndicator(Tint(hex))).focusable());
            parts.push(tile);
        }
    }
    let swatches = line(ui,page,&parts)?;
    let mut channels=Vec::new();
    for (c,title) in ["R","G","B"].into_iter().enumerate(){
        let value=((rgb>>(16-8*c))&255) as u8;
        let label=ui.scene().node(Style::default(),Visual::Text{
            text:title.to_owned(),style:theme.text(theme.small,600,theme.colors.text),
        },&[])?;
        let track=Slider::new(value as f32,0.0,255.0).step(1.0).label(&value.to_string())
            .build(ui,theme,("indicator-rgb",c),move |v|Message::LocalIndicator(Channel(c,v.round() as u8)))?;
        channels.push(line(ui,page,&[label,track])?);
    }
    let sliders=line(ui,page,&channels)?;
    let actions=buttons(ui,page,s,&[("取消",CancelTint),("确定颜色",AcceptTint)])?;
    let header=line(ui,page,&[swatches,actions])?;
    ui.scene().node(Style{
        flex_direction:FlexDirection::Column,gap:page.gap(10.0),
        ..Style::default()
    },Visual::Group,&[header,sliders])
}

pub(super) fn build(ui:&mut Ui<Message>,page:&Page,out:&mut Vec<NodeId>)->Result<(),RenderError>{
    use Action::*;
    let theme=&page.theme;
    let editor=page.settings.indicators.get_or_init(Editor::load);
    let mut s=editor.0.borrow_mut();
    let mut rows=vec![SettingRow::new("输入法图标")
        .build_link(ui,theme,if s.expanded{"收起编辑器"}else{"编辑图标"},Message::LocalIndicator(Expand))?];
    if !s.expanded{out.push(group(ui,theme,&rows)?);return Ok(())}
    if let Some(error)=&s.error{
        rows.push(SettingRow::new("无法读取原方案，已暂停应用").info(error).build(ui,theme)?);
    }
    let compact_actions = page.content_width < page.px(740.0);
    let narrow = page.content_width < page.px(660.0);
    let small = page.content_width < page.px(530.0);
    let n = ((page.content_width-page.px(176.0))/22.0)
        .min(page.px(20.0)).round().clamp(12.0,80.0) as u32;
    let mut samples = Vec::new();
    for t in 0..2 {
        if let Some(pix) = s.preview(t,n) {
            samples.push(themes::picture(ui,pix)?);
        }
    }
    let preview = line(ui,page,&samples)?;
    let row = SettingRow::new("任务栏预览")
        .info("导入图片 ≤ 4 MiB，单边 ≤ 4096 像素")
        .control(preview);
    rows.push((if small {row.stacked()} else {row}).build(ui,theme)?);

    let style = dropdown(ui,page,"indicator-style",
        (&["青简默认","彩色文字","彩色方块","彩色描边"],s.scheme.preset),
        false,|i|Message::LocalIndicator(Preset(i)))?;
    let tone = dropdown(ui,page,"indicator-tone",
        (&["深色任务栏","浅色任务栏"],s.scheme.tone),
        s.scheme.sync,|i|Message::LocalIndicator(Tone(i)))?;
    let label = ui.scene().node(Style::default(),Visual::Text{
        text:"同步深浅".to_owned(),
        style:theme.text(theme.small,400,theme.colors.text),
    },&[])?;
    let toggle = switch(page,s.scheme.sync).build(
        ui,theme,"indicator-sync",Message::LocalIndicator(Sync))?;
    let sync = line(ui,page,&[label,toggle])?;
    let options = line(ui,page,&[style,tone,sync])?;
    let row = SettingRow::new("样式与配色").control(options);
    rows.push((if narrow {row.stacked()} else {row}).build(ui,theme)?);

    let labels = ["中文","英文","越南语","大写锁定"];
    let j = s.selected;
    let select = |v| Message::LocalIndicator(SelectSlot(v));
    let selector = if page.content_width >= page.px(740.0) {
        Segmented::new(&labels,j).build(ui,theme,"indicator-slot",select)?
    } else {
        dropdown(ui,page,"indicator-slot",(&labels,j),false,select)?
    };
    let i = s.scheme.tone*4+j;
    let color = if s.scheme.has_image(i) {"改用颜色".to_owned()}
        else {format!("#{:06X}",s.scheme.color(i))};
    let edit = buttons(ui,page,&s,&[
        (color.as_str(),Color(i)),("导入图片…",Picture(i)),("还原",Clear(i))
    ])?;
    let panel = line(ui,page,&[selector,edit])?;
    let detail = if s.scheme.has_image(i) {"本地图片"} else if s.scheme.custom(i) {
        "自定义颜色"
    } else {"跟随样式"};
    let row = SettingRow::new("状态图标").info(detail).control(panel);
    rows.push((if narrow {row.stacked()} else {row}).build(ui,theme)?);

    if s.picking() {
        let controls=palette(ui,page,&s,s.scheme.color(i))?;
        let heading=format!("{} · {}",labels[j],color);
        rows.push(SettingRow::new(&heading).stacked().control(controls).build(ui,theme)?);
    }

    let mut brands = Vec::new();
    for (slot,name) in [(8usize,"深色"),(9usize,"浅色")] {
        let label = ui.scene().node(Style::default(),Visual::Text{
            text:name.to_owned(),
            style:theme.text(theme.small,400,theme.colors.text),
        },&[])?;
        let action = if s.scheme.has_image(slot) {"更换图片…"} else {"导入图片…"};
        let tools = buttons(ui,page,&s,&[(action,Picture(slot)),("还原",Clear(slot))])?;
        brands.push(line(ui,page,&[label,tools])?);
    }
    let panel = line(ui,page,&brands)?;
    let row = SettingRow::new("品牌图标").info("深浅独立，仅支持图片").control(panel);
    rows.push((if narrow {row.stacked()} else {row}).build(ui,theme)?);

    let bar = buttons(ui,page,&s,&[
        ("撤销",Undo),("重做",Redo),("重新读取",Reload),("全部恢复默认",Reset),
        (if compact_actions {"导入…"} else {"导入方案…"},Import),
        (if compact_actions {"导出…"} else {"导出方案…"},Export),("应用",Apply),
    ])?;
    let row = SettingRow::new("本地方案").info("点击应用后生效").control(bar);
    let row = if narrow {row.stacked()} else {row};
    rows.push(with_notice(ui,page,row,"local_icons")?);
    out.push(group(ui,theme,&rows)?);
    Ok(())
}
