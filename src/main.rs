use rime_mixed_input::{
    load_segmenter, pack_lists,
    segment::{Piece, Split},
    Mixed,
};
use std::{
    io::{self, BufRead},
    path::Path,
};
fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let data = args.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: mixed-query <data-directory> [--split [name=value,...] | --pack <file>]",
        )
    })?;
    let mode = args.next();
    if mode.as_ref().is_some_and(|a| a == "--pack") {
        let out = args
            .next()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "--pack needs a file"))?;
        return std::fs::write(out, pack_lists(Path::new(&data))?);
    }
    if mode.is_some_and(|a| a == "--split") {
        // Route B: print the split with pinyin chunks in brackets, then primary flag and margin.
        // An optional argument overrides parameters, e.g. "switch=2.5,typo=6".
        let spec = args
            .next()
            .map(|a| a.to_string_lossy().into_owned())
            .unwrap_or_default();
        let params = rime_mixed_input::segment::Params::default()
            .parse(&spec)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad parameter list"))?;
        // A count after the parameters prints that many splits, separated by "|", with the
        // English cost as a fourth field.
        let many: usize = args
            .next()
            .and_then(|a| a.to_string_lossy().parse().ok())
            .unwrap_or(0);
        let seg = load_segmenter(Path::new(&data), params)?;
        for line in io::stdin().lock().lines() {
            let line = line?;
            let show = |s: &Split| {
                // A corrected pinyin chunk shows the letters the host would convert.
                let parts: Vec<String> = s
                    .pieces
                    .iter()
                    .enumerate()
                    .map(|(i, p)| match p {
                        Piece::Pinyin(..) => format!("[{}]", s.code(&line, i)),
                        Piece::English(w) => w.clone(),
                    })
                    .collect();
                format!("{}\t{}\t{:.2}", parts.join(" "), s.primary as u8, s.margin)
            };
            if many == 0 {
                println!(
                    "{}",
                    seg.split(&line).as_ref().map(show).unwrap_or_default()
                );
            } else {
                let all: Vec<String> = seg
                    .splits(&line, many)
                    .iter()
                    .map(|s| format!("{}\t{:.2}", show(s), s.english))
                    .collect();
                println!("{}", all.join("|"));
            }
        }
        return Ok(());
    }
    let engine = Mixed::load(Path::new(&data))?;
    for line in io::stdin().lock().lines() {
        println!("{}", engine.query(&line?).unwrap_or_default());
    }
    Ok(())
}
