// Original geometric cover fixtures. No UI is drawn here.
use image::{Rgb, RgbImage};
use std::f64::consts::TAU;
fn mix(a:u32,b:u32,t:f64)->u32{
    [0,8,16].into_iter().fold(0,|v,k| {
        let c=|n:u32|((n>>k)&255u32) as f64;
        v|(((c(a)+(c(b)-c(a))*t.clamp(0.,1.)).round() as u32)<<k)
    })
}
fn rnd(n:f64)->f64{((n*37.153).sin()*1731.345).rem_euclid(1.)-0.5}
fn ridge(x:f64,i:f64)->f64{
    (0..11).map(|k|{
        let f=2.06f64.powi(k);
        ((x*5.0+41.91*i)*f).sin()*0.08/f.powf(0.76)
    }).sum()
}
fn cover(i:usize,x:f64,y:f64)->u32{
    let u=x-0.5;
    let v=y-0.5;
    let r=u.hypot(v);
    match i{
        0=>{
            let mut c=mix(0xff6542,0x940e20,y+x*0.25);
            if r<0.329 {c=mix(0x130d17,0x540919,(1.-r/0.329).powi(2));}
            for j in 0..21{
                let t=j as f64/20.;
                let rad=(u+0.142*t).hypot(v-0.093*t);
                if (rad-(0.402-0.205*t)).abs()<0.0017 {c=mix(0xffb57d,0xffedc8,t);}
            }
            if (u-0.253).hypot(v+0.175)<0.044 {0xfff3c1}else{c}
        }
        1=>{
            let mut c=mix(0x318881,0xe7f2b8,y*1.63);
            if (u-0.082).hypot(y-0.358)<0.216 {c=mix(0xfff7d4,0xcbe5b2,y);}
            for j in 0..7{
                let t=j as f64/6.;
                let h=0.37+0.51*t+ridge(x,j as f64+1.)-0.11*u.abs();
                if y>h{
                    c=mix(mix(0x64a89a,0x001d20,t),0xcceed5,(y-h)*3.3*(1.-t));
                }
            }
            c
        }
        2=>{
            let mut c=mix(0x081647,0x1287fa,y*1.65);
            if (u+0.005).hypot(y-0.42)<0.233 {c=mix(0xf9f1d6,0x4387ec,(y-0.25)*2.66);}
            if y>0.561{
                let f=y-0.561;
                let w=(u+0.23*rnd((y*260.).floor())*(1.-f)+0.06*(y*430.).sin()).abs();
                c=mix(0x061237,0x288df2,(1.3+0.55*rnd((y*460.).floor())-f*3.)*0.7+0.24*(x*20.+y*55.).sin());
                if w<0.21-0.31*f && (y*450.+rnd(y.floor())*x*12.).sin()>0.12+f {c=mix(0xfdffe7,0x3881ed,f*2.4);}
            }
            c
        }
        3=>{
            let p=(x*3.).fract()-0.5;
            let q=(y*3.).fract()-0.5;
            let n=(x*3.).floor() as usize+3*(y*3.).floor() as usize;
            if p.hypot(q)<0.495 && (n%2==0||p>0.){if n==4{0xd74b19}else{0x1c201e}}else{0xffb722}
        }
        4=>{
            let t=1.-((r*2.1-0.65+0.18*(4.*v.atan2(u)+r*8.).sin()).abs()*1.65).clamp(0.,1.);
            mix(mix(0x470c59,0xff447c,t),0xffdaab,t.powf(4.))
        }
        5=>{
            let a=r*18.+3.*(u*4.+v*3.).cos();
            if (a*TAU).sin()>0.{0x13352a}else{0xd4fe67}
        }
        6=>{
            let t=0.74+u*0.4;
            if y>t{0x163665}else if (x-0.66).hypot(y-0.27)<0.146{0xea5232}else if x<0.42&&y>0.36-x*0.43{0x348ca3}else if y>0.54-u*0.3{0xf5b764}else{0xffdfb3}
        }
        7=>{
            let a=y+0.225*(x*6.2+y*5.).sin()*(-u*u*14.).exp();
            if (0.21..0.79).contains(&a)&&(a*480.).sin()>0.0&&u.abs()<0.43 {0x1e2027}else{0xf0e8da}
        }
        8=>mix(0x1a0e3f,0xcb8ffa,(1.-(r-0.32).abs()*3.2).max(0.).powf(2.)*(u*6.+v*6.).cos().abs()),
        _=>{
            let a=(x*6.).fract();
            if y>0.25+0.31*a&&y<0.81+0.09*a{mix(0x991f12,0xff9540,a)}else{0x420f20}
        }
    }
}
fn main(){
    for i in 0..10{
        let img=RgbImage::from_fn(800,800,|x,y|{
            let c=cover(i,x as f64/800.,y as f64/800.);
            let n=rnd((x+y*800)as f64)*14.;
            Rgb([16,8,0].map(|k|(((c>>k)&255) as f64+n) as u8))
        });
        let dir=format!("demo/{i}");
        std::fs::create_dir_all(&dir).unwrap();
        img.save(format!("{dir}/cover.png")).unwrap();
    }
}
