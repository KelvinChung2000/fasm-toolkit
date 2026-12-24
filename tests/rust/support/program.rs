use super::names::Names;
use fasmpp::language::{LoadedProgram, parse_program};
use fasmpp::{Design, FileId};
use fasmpp_assemble::compile;
use fasmpp_elaborate::{DesignError, evaluate, write_design};

pub const HEADER: &str = "design d for \"PART\"\n";

/// A cell on lines 2 to 8, whose input `d` and output `q` a net can join, and a macro that puts
/// `N` of them in a line.
pub const STAGE: &str = "\
macro stage(at: Bel<MIX>) {
  mix = at {
    TABLE.LOW = I0
  }
  d = mix.I0
  q = mix.O
}
macro line<M: Macro, N: Int>(base: Bel) {
  for i in 0..N {
    s[i] = M(base ~+ STRIDE * i)
    if i > 0 {
      s[i - 1].q ~> s[i].d
    }
  }
  d = s[0].d
  q = s[N - 1].q
}
";

/// A text of a mebibyte, which costs more steps than a name.
pub const LONG_TEXT: &str = "\
fn long(n: Int) -> Str {
  if n == 0 {
    return \"0123456789012345678901234567890123456789012345678901234567890123\"
  }
  return long(n - 1) + long(n - 1)
}
t = long(14)
";

impl Names {
    pub fn program(&self, statements: &str) -> LoadedProgram {
        let text = self.fill(&format!("{HEADER}{statements}"));
        parse_program(&text, FileId::MAIN).unwrap().into()
    }

    pub fn evaluated(&self, statements: &str) -> Result<Design, DesignError> {
        evaluate(&self.program(statements), &self.device())
    }

    pub fn design(&self, statements: &str) -> Design {
        self.evaluated(statements).unwrap()
    }

    /// The FASM of a program with `statements`.
    pub fn compiled(&self, statements: &str) -> Result<String, DesignError> {
        let lines = compile(&self.evaluated(statements)?, &self.device())?;
        Ok(fasm::to_text(lines))
    }

    /// The statements of the text of `design`.
    pub fn written(&self, design: &Design) -> String {
        let text = write_design(design, &self.device()).unwrap().text;
        let statements = text.strip_prefix(&self.fill(HEADER)).unwrap();
        statements.trim_start().to_owned()
    }
}

/// The cell `mix` with `entries`, the first on line 3.
pub fn mix(entries: &str) -> String {
    format!("mix = MIX_SITE {{\n{entries}\n}}\n")
}

/// The cell `pad` on line 2 and the net `n` with the paths in `lines`, the first on line 5.
pub fn net(lines: &str) -> String {
    let paths = lines.replace('\n', ",\n");
    format!("pad = PAD_SITE {{}}\n\nn = [\n{paths}\n]\n")
}
