//! Sweep a byte limit through an edit sequence, then free space and finish the same sequence.

use super::support::{in_preamble, in_section, options, spacing};
use crate::editor::{EditError, Editor, SectionEditor, SeparatorSpacing};

type Edit = fn(&mut SectionEditor<'_>) -> Result<(), EditError>;

const HEADER: &str = "[s]\n";
const RESERVE: &str = "reserve=012345678901234567890123456789\n";
const INITIAL: &str = "k=v ;c\n";
// Each expected body is handwritten. Its byte length includes the moved comment and Unicode.
const STEPS: [(Edit, &str); 4] = [
    (|section| section.append_entry("δ", "1"), "k=v ;c\nδ=1\n"),
    (
        |section| section.rename_key("k", "long-key").map(drop),
        "long-key=v ;c\nδ=1\n",
    ),
    (
        |section| section.set("long-key", "λ\\\n"),
        " ;c\nlong-key=λ\\\n\nδ=1\n",
    ),
    (
        |section| section.append_body_lines(&["; keep", "x: y"]),
        " ;c\nlong-key=λ\\\n\nδ=1\n; keep\nx: y\n",
    ),
];

#[test]
fn a_size_refusal_can_be_retried_after_freeing_space_at_every_step() {
    let parse = options(false, true);
    let edit = spacing(SeparatorSpacing::Compact);
    let source = format!("{RESERVE}{HEADER}{INITIAL}");
    let final_body = STEPS.last().unwrap().1;
    let max_needed = RESERVE.len() + HEADER.len() + final_body.len();
    // Dropping the reserve makes even the completed document fit at the smallest budget.
    assert!(HEADER.len() + final_body.len() <= source.len());
    for max in source.len()..=max_needed {
        // Miri exercises one refusal and its recovery. Native runs sweep every byte.
        if cfg!(miri) && max != source.len() {
            continue;
        }
        let mut editor = Editor::with_len_max(&source, &parse, &edit, max).unwrap();
        let mut reserve = RESERVE;
        for (index, (apply, body)) in STEPS.iter().enumerate() {
            let len = reserve.len() + HEADER.len() + body.len();
            if len > max {
                // A transient refusal and repeated attempts must preserve the very same tree.
                for _ in 0..2 {
                    assert_eq!(
                        in_section(&mut editor, "s", apply),
                        Err(EditError::DocumentTooLarge { len, max }),
                        "step {index}, max {max}",
                    );
                }
                assert_eq!(
                    in_preamble(&mut editor, |preamble| preamble.remove_entry("reserve")),
                    Ok(true)
                );
                reserve = "";
            }
            in_section(&mut editor, "s", apply).unwrap();
            assert_eq!(
                editor.finish(),
                format!("{reserve}{HEADER}{body}"),
                "max {max}"
            );
        }
    }
}
