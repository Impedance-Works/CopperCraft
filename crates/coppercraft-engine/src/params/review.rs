//! Parameter lists; see the parent module.

use super::{Kind, Param, p};

const COMMENT: Param = p("comment", Kind::Any, true, "The comment's number or id (review.list).");
const AUTHOR: Param = p("author", Kind::Text, false, "Who is writing; default \"Agent\".");
const NOTE: Param = p("note", Kind::Text, false, "A line for the thread; default none.");

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        "review.list" => Some(const { &[
            p("status", Kind::Choice(&["open", "accepted", "declined", "done", "closed", "todo"]), false, "Only these; \"todo\" is open and accepted. Default all."),
            p("comment", Kind::Any, false, "Only this comment, by number or id; default all."),
        ] }),
        "review.add" => Some(const { &[
            p("text", Kind::Text, true, "What the comment says."),
            p("sheet", Kind::Whole, false, "Schematic sheet index; give sheet or board."),
            p("board", Kind::Whole, false, "Board index; give sheet or board."),
            p("part", Kind::Text, false, "Designator it is about; give one of part, pin, net, object or at."),
            p("pin", Kind::Pin, false, "Pin it is about, such as \"R1.2\"."),
            p("net", Kind::Net, false, "Net it is about."),
            p("object", Kind::Whole, false, "Id of any other object it is about."),
            p("at", Kind::Point, false, "The spot [x, y]; with an object, where on it."),
            p("markup", Kind::Any, false, "Drawings as [{type: pen|arrow|box|cloud, points or a and b}, {type: text, at, text}]; default none."),
            AUTHOR,
        ] }),
        "review.reply" => Some(const { &[COMMENT, p("text", Kind::Text, true, "The reply."), AUTHOR] }),
        "review.accept" | "review.close" | "review.reopen" => Some(const { &[COMMENT, NOTE, AUTHOR] }),
        "review.decline" => Some(const { &[COMMENT, p("reason", Kind::Text, true, "Why not."), AUTHOR] }),
        "review.done" => Some(const { &[COMMENT, p("note", Kind::Text, true, "One line on what changed."), AUTHOR] }),
        "review.markup" => Some(const { &[
            COMMENT,
            p("shapes", Kind::Any, false, "Drawings to add, as review.add's markup."),
            p("erase", Kind::Any, false, "List of the ids of drawings to remove."),
            AUTHOR,
        ] }),
        _ => None,
    }
}
