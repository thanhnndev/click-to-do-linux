fn main() {
    let b = std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    let m = click_to_do::onnx::load(&b).unwrap();
    println!("in {:?} out {:?}", m.inputs, m.outputs);
    for n in &m.nodes {
        if n.op == "Identity" {
            continue;
        }
        let ins: Vec<String> = n
            .inputs
            .iter()
            .map(|i| match m.inits.get(i) {
                Some(t) if t.dims.iter().product::<usize>() == 1 => format!("{i}={:?}", t.data),
                Some(t) => format!("{i}{:?}", t.dims),
                None => i.clone(),
            })
            .collect();
        let at: Vec<String> = n
            .attrs
            .iter()
            .map(|(k, a)| {
                format!("{k}={:?}{:?}{:?}{:?}", a.i, a.f, a.s, a.ints)
                    .replace("None", "")
                    .replace("[]", "")
            })
            .collect();
        println!(
            "{} {} -> {:?} {}",
            n.op,
            ins.join(" , "),
            n.outputs,
            at.join(" ")
        );
    }
}
