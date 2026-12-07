//! Token and node kinds, and the rowan `Language` binding.

macro_rules! syntax_kinds {
    ($($(#[$doc:meta])* $name:ident,)*) => {
        /// Every token and node kind in the `.nss` syntax tree.
        #[allow(non_camel_case_types)]
        #[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
        #[repr(u16)]
        pub enum SyntaxKind {
            $($(#[$doc])* $name,)*
        }

        impl SyntaxKind {
            const ALL: &'static [SyntaxKind] = &[$(SyntaxKind::$name,)*];
        }
    };
}

syntax_kinds! {
    // Trivia
    WHITESPACE,
    LINE_COMMENT,
    BLOCK_COMMENT,
    // Literals
    SQ_STRING,
    BT_STRING,
    DQ_STRING,
    NUMBER,
    COLOR,
    GLYPH,
    // Identifier
    IDENT,
    // Punctuation
    L_PAREN,
    R_PAREN,
    L_BRACE,
    R_BRACE,
    L_BRACK,
    R_BRACK,
    COMMA,
    DOT,
    EQ,
    COLON,
    QUESTION,
    DOLLAR,
    AT,
    // Operators
    EQ2,
    NEQ,
    LT,
    LE,
    GT,
    GE,
    AMP2,
    PIPE2,
    AMP,
    PIPE,
    CARET,
    BANG,
    TILDE,
    PLUS,
    MINUS,
    STAR,
    SLASH,
    PERCENT,
    SHL,
    SHR,
    PLUS_EQ,
    MINUS_EQ,
    // Unrecognized character
    ERROR_TOKEN,
    // Entries
    ROOT,
    ITEM,
    MENU,
    SEPARATOR,
    MODIFY,
    REMOVE,
    // Property structure
    PROP_LIST,
    PROPERTY,
    PROP_NAME,
    ITEM_BODY,
    MENU_BODY,
    // Sections
    SECTION,
    KEY_PATH,
    BLOCK,
    ASSIGN,
    // Declarations
    VAR_DECL,
    IMAGE_DECL,
    IMAGE_NAMES,
    IMPORT,
    // Expressions
    LITERAL,
    NAME_REF,
    CALL_EXPR,
    ARG_LIST,
    MEMBER_EXPR,
    INDEX_EXPR,
    PAREN_EXPR,
    INTERP_EXPR,
    ARRAY_EXPR,
    PREFIX_EXPR,
    BIN_EXPR,
    TERNARY_EXPR,
    ASSIGN_EXPR,
    BLOCK_EXPR,
    ELSE_CLAUSE,
    // Errors
    ERROR,
}

impl SyntaxKind {
    /// Whitespace and comments, which never affect structure.
    pub fn is_trivia(self) -> bool {
        matches!(
            self,
            SyntaxKind::WHITESPACE | SyntaxKind::LINE_COMMENT | SyntaxKind::BLOCK_COMMENT
        )
    }
}

impl From<SyntaxKind> for rowan::SyntaxKind {
    fn from(kind: SyntaxKind) -> Self {
        rowan::SyntaxKind(kind as u16)
    }
}

/// The rowan language marker for `.nss`.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum NssLang {}

impl rowan::Language for NssLang {
    type Kind = SyntaxKind;

    fn kind_from_raw(raw: rowan::SyntaxKind) -> SyntaxKind {
        SyntaxKind::ALL[usize::from(raw.0)]
    }

    fn kind_to_raw(kind: SyntaxKind) -> rowan::SyntaxKind {
        kind.into()
    }
}

pub type SyntaxNode = rowan::SyntaxNode<NssLang>;
pub type SyntaxToken = rowan::SyntaxToken<NssLang>;
pub type SyntaxElement = rowan::SyntaxElement<NssLang>;
