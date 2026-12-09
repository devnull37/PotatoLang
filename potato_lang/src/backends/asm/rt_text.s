# =====================================================================================
#  PotatoLang x86-64 runtime, part 4 of 6: TEXT                                    🥔
#
#  The text built-ins: length, upper, lower, trim, peel, split, join, contains, replace,
#  starts_with, ends_with, chars, index_of, slice and reverse.
#
#  Every built-in gets its arguments as an array of 16-byte values (tag, payload):
#      bi_<name>(rdi = the arguments, rsi = how many, rdx = the name the program used)
#  and gives back one value in (rax, rdx). The wording of every error is copied from
#  src/interp.rs (call_builtin), word for word.
#
#  Texts are UTF-8, and every position or length counts CHARACTERS (Unicode scalar values,
#  like Rust's chars()), never bytes. So the code walks texts one character at a time with
#  p_utf8_decode (rt_core.s). Peeling, splitting and trimming all use the same White_Space
#  test as Rust: p_is_white.
# =====================================================================================

# ----------------------------------------------------------------------------------
#  Texts this part needs. (The shared ones, like p_txt_k_text and p_txt_empty, are in
#  rt_core.s.)
# ----------------------------------------------------------------------------------
    TEXTLIT t_txt_dot, "."
    TEXTLIT t_txt_works_mid, "' works on lists and text, not "
    TEXTLIT t_txt_name_slice, "slice"
    TEXTLIT t_txt_name_index_of, "index_of"
    TEXTLIT t_txt_name_reverse, "reverse"

# ----------------------------------------------------------------------------------
#  Greek final sigma: two range tables. The baker's case tables map a capital sigma
#  to the small sigma (the table works one character at a time), but Rust's to_lowercase
#  (and so the interpreter) writes the FINAL sigma (ς, U+03C2) at the end of a word.
#  txt_ignorable_ranges lists the Case_Ignorable characters (apostrophes, dots, combining
#  accents...) and txt_cased_ranges lists the Cased letters that are not Case_Ignorable.
#  Both come from the Unicode data inside the Rust toolchain that builds the interpreter
#  (checked by lowercasing "AΣ<c>A" and "<c>Σ" for every code point), so they agree with it.
# ----------------------------------------------------------------------------------
    .section .rodata.txt_ignorable_ranges,"a",@progbits
    .balign 8
txt_ignorable_ranges:  # 464 ranges of Case_Ignorable code points (lo, hi)
    .quad 464
    .long 0x27, 0x27, 0x2E, 0x2E, 0x3A, 0x3A, 0x5E, 0x5E
    .long 0x60, 0x60, 0xA8, 0xA8, 0xAD, 0xAD, 0xAF, 0xAF
    .long 0xB4, 0xB4, 0xB7, 0xB8, 0x2B0, 0x36F, 0x374, 0x375
    .long 0x37A, 0x37A, 0x384, 0x385, 0x387, 0x387, 0x483, 0x489
    .long 0x559, 0x559, 0x55F, 0x55F, 0x591, 0x5BD, 0x5BF, 0x5BF
    .long 0x5C1, 0x5C2, 0x5C4, 0x5C5, 0x5C7, 0x5C7, 0x5F4, 0x5F4
    .long 0x600, 0x605, 0x610, 0x61A, 0x61C, 0x61C, 0x640, 0x640
    .long 0x64B, 0x65F, 0x670, 0x670, 0x6D6, 0x6DD, 0x6DF, 0x6E8
    .long 0x6EA, 0x6ED, 0x70F, 0x70F, 0x711, 0x711, 0x730, 0x74A
    .long 0x7A6, 0x7B0, 0x7EB, 0x7F5, 0x7FA, 0x7FA, 0x7FD, 0x7FD
    .long 0x816, 0x82D, 0x859, 0x85B, 0x888, 0x888, 0x890, 0x891
    .long 0x897, 0x89F, 0x8C9, 0x902, 0x93A, 0x93A, 0x93C, 0x93C
    .long 0x941, 0x948, 0x94D, 0x94D, 0x951, 0x957, 0x962, 0x963
    .long 0x971, 0x971, 0x981, 0x981, 0x9BC, 0x9BC, 0x9C1, 0x9C4
    .long 0x9CD, 0x9CD, 0x9E2, 0x9E3, 0x9FE, 0x9FE, 0xA01, 0xA02
    .long 0xA3C, 0xA3C, 0xA41, 0xA42, 0xA47, 0xA48, 0xA4B, 0xA4D
    .long 0xA51, 0xA51, 0xA70, 0xA71, 0xA75, 0xA75, 0xA81, 0xA82
    .long 0xABC, 0xABC, 0xAC1, 0xAC5, 0xAC7, 0xAC8, 0xACD, 0xACD
    .long 0xAE2, 0xAE3, 0xAFA, 0xAFF, 0xB01, 0xB01, 0xB3C, 0xB3C
    .long 0xB3F, 0xB3F, 0xB41, 0xB44, 0xB4D, 0xB4D, 0xB55, 0xB56
    .long 0xB62, 0xB63, 0xB82, 0xB82, 0xBC0, 0xBC0, 0xBCD, 0xBCD
    .long 0xC00, 0xC00, 0xC04, 0xC04, 0xC3C, 0xC3C, 0xC3E, 0xC40
    .long 0xC46, 0xC48, 0xC4A, 0xC4D, 0xC55, 0xC56, 0xC62, 0xC63
    .long 0xC81, 0xC81, 0xCBC, 0xCBC, 0xCBF, 0xCBF, 0xCC6, 0xCC6
    .long 0xCCC, 0xCCD, 0xCE2, 0xCE3, 0xD00, 0xD01, 0xD3B, 0xD3C
    .long 0xD41, 0xD44, 0xD4D, 0xD4D, 0xD62, 0xD63, 0xD81, 0xD81
    .long 0xDCA, 0xDCA, 0xDD2, 0xDD4, 0xDD6, 0xDD6, 0xE31, 0xE31
    .long 0xE34, 0xE3A, 0xE46, 0xE4E, 0xEB1, 0xEB1, 0xEB4, 0xEBC
    .long 0xEC6, 0xEC6, 0xEC8, 0xECE, 0xF18, 0xF19, 0xF35, 0xF35
    .long 0xF37, 0xF37, 0xF39, 0xF39, 0xF71, 0xF7E, 0xF80, 0xF84
    .long 0xF86, 0xF87, 0xF8D, 0xF97, 0xF99, 0xFBC, 0xFC6, 0xFC6
    .long 0x102D, 0x1030, 0x1032, 0x1037, 0x1039, 0x103A, 0x103D, 0x103E
    .long 0x1058, 0x1059, 0x105E, 0x1060, 0x1071, 0x1074, 0x1082, 0x1082
    .long 0x1085, 0x1086, 0x108D, 0x108D, 0x109D, 0x109D, 0x10FC, 0x10FC
    .long 0x135D, 0x135F, 0x1712, 0x1714, 0x1732, 0x1733, 0x1752, 0x1753
    .long 0x1772, 0x1773, 0x17B4, 0x17B5, 0x17B7, 0x17BD, 0x17C6, 0x17C6
    .long 0x17C9, 0x17D3, 0x17D7, 0x17D7, 0x17DD, 0x17DD, 0x180B, 0x180F
    .long 0x1843, 0x1843, 0x1885, 0x1886, 0x18A9, 0x18A9, 0x1920, 0x1922
    .long 0x1927, 0x1928, 0x1932, 0x1932, 0x1939, 0x193B, 0x1A17, 0x1A18
    .long 0x1A1B, 0x1A1B, 0x1A56, 0x1A56, 0x1A58, 0x1A5E, 0x1A60, 0x1A60
    .long 0x1A62, 0x1A62, 0x1A65, 0x1A6C, 0x1A73, 0x1A7C, 0x1A7F, 0x1A7F
    .long 0x1AA7, 0x1AA7, 0x1AB0, 0x1ADD, 0x1AE0, 0x1AEB, 0x1B00, 0x1B03
    .long 0x1B34, 0x1B34, 0x1B36, 0x1B3A, 0x1B3C, 0x1B3C, 0x1B42, 0x1B42
    .long 0x1B6B, 0x1B73, 0x1B80, 0x1B81, 0x1BA2, 0x1BA5, 0x1BA8, 0x1BA9
    .long 0x1BAB, 0x1BAD, 0x1BE6, 0x1BE6, 0x1BE8, 0x1BE9, 0x1BED, 0x1BED
    .long 0x1BEF, 0x1BF1, 0x1C2C, 0x1C33, 0x1C36, 0x1C37, 0x1C78, 0x1C7D
    .long 0x1CD0, 0x1CD2, 0x1CD4, 0x1CE0, 0x1CE2, 0x1CE8, 0x1CED, 0x1CED
    .long 0x1CF4, 0x1CF4, 0x1CF8, 0x1CF9, 0x1D2C, 0x1D6A, 0x1D78, 0x1D78
    .long 0x1D9B, 0x1DFF, 0x1FBD, 0x1FBD, 0x1FBF, 0x1FC1, 0x1FCD, 0x1FCF
    .long 0x1FDD, 0x1FDF, 0x1FED, 0x1FEF, 0x1FFD, 0x1FFE, 0x200B, 0x200F
    .long 0x2018, 0x2019, 0x2024, 0x2024, 0x2027, 0x2027, 0x202A, 0x202E
    .long 0x2060, 0x2064, 0x2066, 0x206F, 0x2071, 0x2071, 0x207F, 0x207F
    .long 0x2090, 0x209C, 0x20D0, 0x20F0, 0x2C7C, 0x2C7D, 0x2CEF, 0x2CF1
    .long 0x2D6F, 0x2D6F, 0x2D7F, 0x2D7F, 0x2DE0, 0x2DFF, 0x2E2F, 0x2E2F
    .long 0x3005, 0x3005, 0x302A, 0x302D, 0x3031, 0x3035, 0x303B, 0x303B
    .long 0x3099, 0x309E, 0x30FC, 0x30FE, 0xA015, 0xA015, 0xA4F8, 0xA4FD
    .long 0xA60C, 0xA60C, 0xA66F, 0xA672, 0xA674, 0xA67D, 0xA67F, 0xA67F
    .long 0xA69C, 0xA69F, 0xA6F0, 0xA6F1, 0xA700, 0xA721, 0xA770, 0xA770
    .long 0xA788, 0xA78A, 0xA7F1, 0xA7F4, 0xA7F8, 0xA7F9, 0xA802, 0xA802
    .long 0xA806, 0xA806, 0xA80B, 0xA80B, 0xA825, 0xA826, 0xA82C, 0xA82C
    .long 0xA8C4, 0xA8C5, 0xA8E0, 0xA8F1, 0xA8FF, 0xA8FF, 0xA926, 0xA92D
    .long 0xA947, 0xA951, 0xA980, 0xA982, 0xA9B3, 0xA9B3, 0xA9B6, 0xA9B9
    .long 0xA9BC, 0xA9BD, 0xA9CF, 0xA9CF, 0xA9E5, 0xA9E6, 0xAA29, 0xAA2E
    .long 0xAA31, 0xAA32, 0xAA35, 0xAA36, 0xAA43, 0xAA43, 0xAA4C, 0xAA4C
    .long 0xAA70, 0xAA70, 0xAA7C, 0xAA7C, 0xAAB0, 0xAAB0, 0xAAB2, 0xAAB4
    .long 0xAAB7, 0xAAB8, 0xAABE, 0xAABF, 0xAAC1, 0xAAC1, 0xAADD, 0xAADD
    .long 0xAAEC, 0xAAED, 0xAAF3, 0xAAF4, 0xAAF6, 0xAAF6, 0xAB5B, 0xAB5F
    .long 0xAB69, 0xAB6B, 0xABE5, 0xABE5, 0xABE8, 0xABE8, 0xABED, 0xABED
    .long 0xFB1E, 0xFB1E, 0xFBB2, 0xFBC2, 0xFE00, 0xFE0F, 0xFE13, 0xFE13
    .long 0xFE20, 0xFE2F, 0xFE52, 0xFE52, 0xFE55, 0xFE55, 0xFEFF, 0xFEFF
    .long 0xFF07, 0xFF07, 0xFF0E, 0xFF0E, 0xFF1A, 0xFF1A, 0xFF3E, 0xFF3E
    .long 0xFF40, 0xFF40, 0xFF70, 0xFF70, 0xFF9E, 0xFF9F, 0xFFE3, 0xFFE3
    .long 0xFFF9, 0xFFFB, 0x101FD, 0x101FD, 0x102E0, 0x102E0, 0x10376, 0x1037A
    .long 0x10780, 0x10785, 0x10787, 0x107B0, 0x107B2, 0x107BA, 0x10A01, 0x10A03
    .long 0x10A05, 0x10A06, 0x10A0C, 0x10A0F, 0x10A38, 0x10A3A, 0x10A3F, 0x10A3F
    .long 0x10AE5, 0x10AE6, 0x10D24, 0x10D27, 0x10D4E, 0x10D4E, 0x10D69, 0x10D6D
    .long 0x10D6F, 0x10D6F, 0x10EAB, 0x10EAC, 0x10EC5, 0x10EC5, 0x10EFA, 0x10EFF
    .long 0x10F46, 0x10F50, 0x10F82, 0x10F85, 0x11001, 0x11001, 0x11038, 0x11046
    .long 0x11070, 0x11070, 0x11073, 0x11074, 0x1107F, 0x11081, 0x110B3, 0x110B6
    .long 0x110B9, 0x110BA, 0x110BD, 0x110BD, 0x110C2, 0x110C2, 0x110CD, 0x110CD
    .long 0x11100, 0x11102, 0x11127, 0x1112B, 0x1112D, 0x11134, 0x11173, 0x11173
    .long 0x11180, 0x11181, 0x111B6, 0x111BE, 0x111C9, 0x111CC, 0x111CF, 0x111CF
    .long 0x1122F, 0x11231, 0x11234, 0x11234, 0x11236, 0x11237, 0x1123E, 0x1123E
    .long 0x11241, 0x11241, 0x112DF, 0x112DF, 0x112E3, 0x112EA, 0x11300, 0x11301
    .long 0x1133B, 0x1133C, 0x11340, 0x11340, 0x11366, 0x1136C, 0x11370, 0x11374
    .long 0x113BB, 0x113C0, 0x113CE, 0x113CE, 0x113D0, 0x113D0, 0x113D2, 0x113D2
    .long 0x113E1, 0x113E2, 0x11438, 0x1143F, 0x11442, 0x11444, 0x11446, 0x11446
    .long 0x1145E, 0x1145E, 0x114B3, 0x114B8, 0x114BA, 0x114BA, 0x114BF, 0x114C0
    .long 0x114C2, 0x114C3, 0x115B2, 0x115B5, 0x115BC, 0x115BD, 0x115BF, 0x115C0
    .long 0x115DC, 0x115DD, 0x11633, 0x1163A, 0x1163D, 0x1163D, 0x1163F, 0x11640
    .long 0x116AB, 0x116AB, 0x116AD, 0x116AD, 0x116B0, 0x116B5, 0x116B7, 0x116B7
    .long 0x1171D, 0x1171D, 0x1171F, 0x1171F, 0x11722, 0x11725, 0x11727, 0x1172B
    .long 0x1182F, 0x11837, 0x11839, 0x1183A, 0x1193B, 0x1193C, 0x1193E, 0x1193E
    .long 0x11943, 0x11943, 0x119D4, 0x119D7, 0x119DA, 0x119DB, 0x119E0, 0x119E0
    .long 0x11A01, 0x11A0A, 0x11A33, 0x11A38, 0x11A3B, 0x11A3E, 0x11A47, 0x11A47
    .long 0x11A51, 0x11A56, 0x11A59, 0x11A5B, 0x11A8A, 0x11A96, 0x11A98, 0x11A99
    .long 0x11B60, 0x11B60, 0x11B62, 0x11B64, 0x11B66, 0x11B66, 0x11C30, 0x11C36
    .long 0x11C38, 0x11C3D, 0x11C3F, 0x11C3F, 0x11C92, 0x11CA7, 0x11CAA, 0x11CB0
    .long 0x11CB2, 0x11CB3, 0x11CB5, 0x11CB6, 0x11D31, 0x11D36, 0x11D3A, 0x11D3A
    .long 0x11D3C, 0x11D3D, 0x11D3F, 0x11D45, 0x11D47, 0x11D47, 0x11D90, 0x11D91
    .long 0x11D95, 0x11D95, 0x11D97, 0x11D97, 0x11DD9, 0x11DD9, 0x11EF3, 0x11EF4
    .long 0x11F00, 0x11F01, 0x11F36, 0x11F3A, 0x11F40, 0x11F40, 0x11F42, 0x11F42
    .long 0x11F5A, 0x11F5A, 0x13430, 0x13440, 0x13447, 0x13455, 0x1611E, 0x16129
    .long 0x1612D, 0x1612F, 0x16AF0, 0x16AF4, 0x16B30, 0x16B36, 0x16B40, 0x16B43
    .long 0x16D40, 0x16D42, 0x16D6B, 0x16D6C, 0x16F4F, 0x16F4F, 0x16F8F, 0x16F9F
    .long 0x16FE0, 0x16FE1, 0x16FE3, 0x16FE4, 0x16FF2, 0x16FF3, 0x1AFF0, 0x1AFF3
    .long 0x1AFF5, 0x1AFFB, 0x1AFFD, 0x1AFFE, 0x1BC9D, 0x1BC9E, 0x1BCA0, 0x1BCA3
    .long 0x1CF00, 0x1CF2D, 0x1CF30, 0x1CF46, 0x1D167, 0x1D169, 0x1D173, 0x1D182
    .long 0x1D185, 0x1D18B, 0x1D1AA, 0x1D1AD, 0x1D242, 0x1D244, 0x1DA00, 0x1DA36
    .long 0x1DA3B, 0x1DA6C, 0x1DA75, 0x1DA75, 0x1DA84, 0x1DA84, 0x1DA9B, 0x1DA9F
    .long 0x1DAA1, 0x1DAAF, 0x1E000, 0x1E006, 0x1E008, 0x1E018, 0x1E01B, 0x1E021
    .long 0x1E023, 0x1E024, 0x1E026, 0x1E02A, 0x1E030, 0x1E06D, 0x1E08F, 0x1E08F
    .long 0x1E130, 0x1E13D, 0x1E2AE, 0x1E2AE, 0x1E2EC, 0x1E2EF, 0x1E4EB, 0x1E4EF
    .long 0x1E5EE, 0x1E5EF, 0x1E6E3, 0x1E6E3, 0x1E6E6, 0x1E6E6, 0x1E6EE, 0x1E6EF
    .long 0x1E6F5, 0x1E6F5, 0x1E6FF, 0x1E6FF, 0x1E8D0, 0x1E8D6, 0x1E944, 0x1E94B
    .long 0x1F3FB, 0x1F3FF, 0xE0001, 0xE0001, 0xE0020, 0xE007F, 0xE0100, 0xE01EF

    .section .rodata.txt_cased_ranges,"a",@progbits
    .balign 8
txt_cased_ranges:  # 151 ranges of Cased code points that are not Case_Ignorable
    .quad 151
    .long 0x41, 0x5A, 0x61, 0x7A, 0xAA, 0xAA, 0xB5, 0xB5
    .long 0xBA, 0xBA, 0xC0, 0xD6, 0xD8, 0xF6, 0xF8, 0x1BA
    .long 0x1BC, 0x1BF, 0x1C4, 0x293, 0x296, 0x2AF, 0x370, 0x373
    .long 0x376, 0x377, 0x37B, 0x37D, 0x37F, 0x37F, 0x386, 0x386
    .long 0x388, 0x38A, 0x38C, 0x38C, 0x38E, 0x3A1, 0x3A3, 0x3F5
    .long 0x3F7, 0x481, 0x48A, 0x52F, 0x531, 0x556, 0x560, 0x588
    .long 0x10A0, 0x10C5, 0x10C7, 0x10C7, 0x10CD, 0x10CD, 0x10D0, 0x10FA
    .long 0x10FD, 0x10FF, 0x13A0, 0x13F5, 0x13F8, 0x13FD, 0x1C80, 0x1C8A
    .long 0x1C90, 0x1CBA, 0x1CBD, 0x1CBF, 0x1D00, 0x1D2B, 0x1D6B, 0x1D77
    .long 0x1D79, 0x1D9A, 0x1E00, 0x1F15, 0x1F18, 0x1F1D, 0x1F20, 0x1F45
    .long 0x1F48, 0x1F4D, 0x1F50, 0x1F57, 0x1F59, 0x1F59, 0x1F5B, 0x1F5B
    .long 0x1F5D, 0x1F5D, 0x1F5F, 0x1F7D, 0x1F80, 0x1FB4, 0x1FB6, 0x1FBC
    .long 0x1FBE, 0x1FBE, 0x1FC2, 0x1FC4, 0x1FC6, 0x1FCC, 0x1FD0, 0x1FD3
    .long 0x1FD6, 0x1FDB, 0x1FE0, 0x1FEC, 0x1FF2, 0x1FF4, 0x1FF6, 0x1FFC
    .long 0x2102, 0x2102, 0x2107, 0x2107, 0x210A, 0x2113, 0x2115, 0x2115
    .long 0x2119, 0x211D, 0x2124, 0x2124, 0x2126, 0x2126, 0x2128, 0x2128
    .long 0x212A, 0x212D, 0x212F, 0x2134, 0x2139, 0x2139, 0x213C, 0x213F
    .long 0x2145, 0x2149, 0x214E, 0x214E, 0x2160, 0x217F, 0x2183, 0x2184
    .long 0x24B6, 0x24E9, 0x2C00, 0x2C7B, 0x2C7E, 0x2CE4, 0x2CEB, 0x2CEE
    .long 0x2CF2, 0x2CF3, 0x2D00, 0x2D25, 0x2D27, 0x2D27, 0x2D2D, 0x2D2D
    .long 0xA640, 0xA66D, 0xA680, 0xA69B, 0xA722, 0xA76F, 0xA771, 0xA787
    .long 0xA78B, 0xA78E, 0xA790, 0xA7DC, 0xA7F5, 0xA7F6, 0xA7FA, 0xA7FA
    .long 0xAB30, 0xAB5A, 0xAB60, 0xAB68, 0xAB70, 0xABBF, 0xFB00, 0xFB06
    .long 0xFB13, 0xFB17, 0xFF21, 0xFF3A, 0xFF41, 0xFF5A, 0x10400, 0x1044F
    .long 0x104B0, 0x104D3, 0x104D8, 0x104FB, 0x10570, 0x1057A, 0x1057C, 0x1058A
    .long 0x1058C, 0x10592, 0x10594, 0x10595, 0x10597, 0x105A1, 0x105A3, 0x105B1
    .long 0x105B3, 0x105B9, 0x105BB, 0x105BC, 0x10C80, 0x10CB2, 0x10CC0, 0x10CF2
    .long 0x10D50, 0x10D65, 0x10D70, 0x10D85, 0x118A0, 0x118DF, 0x16E40, 0x16E7F
    .long 0x16EA0, 0x16EB8, 0x16EBB, 0x16ED3, 0x1D400, 0x1D454, 0x1D456, 0x1D49C
    .long 0x1D49E, 0x1D49F, 0x1D4A2, 0x1D4A2, 0x1D4A5, 0x1D4A6, 0x1D4A9, 0x1D4AC
    .long 0x1D4AE, 0x1D4B9, 0x1D4BB, 0x1D4BB, 0x1D4BD, 0x1D4C3, 0x1D4C5, 0x1D505
    .long 0x1D507, 0x1D50A, 0x1D50D, 0x1D514, 0x1D516, 0x1D51C, 0x1D51E, 0x1D539
    .long 0x1D53B, 0x1D53E, 0x1D540, 0x1D544, 0x1D546, 0x1D546, 0x1D54A, 0x1D550
    .long 0x1D552, 0x1D6A5, 0x1D6A8, 0x1D6C0, 0x1D6C2, 0x1D6DA, 0x1D6DC, 0x1D6FA
    .long 0x1D6FC, 0x1D714, 0x1D716, 0x1D734, 0x1D736, 0x1D74E, 0x1D750, 0x1D76E
    .long 0x1D770, 0x1D788, 0x1D78A, 0x1D7A8, 0x1D7AA, 0x1D7C2, 0x1D7C4, 0x1D7CB
    .long 0x1DF00, 0x1DF09, 0x1DF0B, 0x1DF1E, 0x1DF25, 0x1DF2A, 0x1E900, 0x1E943
    .long 0x1F130, 0x1F149, 0x1F150, 0x1F169, 0x1F170, 0x1F189

# ==================================================================================
#  The built-ins, in the order of ABI.md
# ==================================================================================

# bi_length(args, n, name): how many items a list has, or how many characters a text has.
# Anything else: "'<name>' works on lists and text, not <desc>."
    .section .text.bi_length,"ax",@progbits
    .globl bi_length
bi_length:
    cmp QWORD PTR [rdi], TAG_LIST
    je .Lbi_length_list
    cmp QWORD PTR [rdi], TAG_TEXT
    jne .Lbi_length_bad
    push rbx                          # one push: the stack is 16-aligned for the call below
    mov rbx, QWORD PTR [rdi + 8]      # the text object
    lea rdi, [rbx + 8]                # its bytes
    mov rsi, QWORD PTR [rbx]          # and how many bytes it has
    call p_utf8_count                 # rax = how many characters
    mov rdx, rax
    mov eax, TAG_INT
    pop rbx
    ret
.Lbi_length_list:
    mov rax, QWORD PTR [rdi + 8]      # the list object
    mov rdx, QWORD PTR [rax + LIST_LEN]
    mov eax, TAG_INT
    ret
.Lbi_length_bad:
    mov rcx, QWORD PTR [rdi + 8]      # the payload of the thing we were given
    mov rsi, QWORD PTR [rdi]          # and its tag
    mov rdi, rdx                      # the name the program used
    mov rdx, rcx
    jmp txt_fail_works

# bi_upper(args, n, name): the text in capitals. Rust rules: ß becomes SS.
    .section .text.bi_upper,"ax",@progbits
    .globl bi_upper
bi_upper:
    cmp QWORD PTR [rdi], TAG_TEXT
    jne .Lbi_upper_wants
    sub rsp, 8                        # align the stack for the call
    mov rdi, QWORD PTR [rdi + 8]      # the text object
    call p_text_upper                 # rax = the new text
    mov rdx, rax
    mov eax, TAG_TEXT
    add rsp, 8
    ret
.Lbi_upper_wants:
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    jmp txt_want_text

# bi_lower(args, n, name): the text in small letters. Rust rules: İ becomes i + dot,
# and a Greek capital sigma at the end of a word becomes ς.
    .section .text.bi_lower,"ax",@progbits
    .globl bi_lower
bi_lower:
    cmp QWORD PTR [rdi], TAG_TEXT
    jne .Lbi_lower_wants
    sub rsp, 8
    mov rdi, QWORD PTR [rdi + 8]
    call p_text_lower
    mov rdx, rax
    mov eax, TAG_TEXT
    add rsp, 8
    ret
.Lbi_lower_wants:
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    jmp txt_want_text

# bi_trim(args, n, name): the text without White_Space at either end.
    .section .text.bi_trim,"ax",@progbits
    .globl bi_trim
bi_trim:
    cmp QWORD PTR [rdi], TAG_TEXT
    jne .Lbi_trim_wants
    push rbx                          # one push: aligned for the calls below
    mov rbx, QWORD PTR [rdi + 8]      # the text object
    lea rdi, [rbx + 8]
    mov rsi, QWORD PTR [rbx]
    call p_trim_bounds                # rax = first byte kept, rdx = the byte after the last
    mov rsi, rdx
    sub rsi, rax                      # how many bytes are kept
    lea rdi, [rbx + rax + 8]          # the first byte kept
    call p_text_from
    mov rdx, rax
    mov eax, TAG_TEXT
    pop rbx
    ret
.Lbi_trim_wants:
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    jmp txt_want_text

# bi_peel(args, n, name): the potato peeler. Like trim, but the punctuation skins come off
# too. Peeled characters are
# White_Space and ASCII punctuation (!"#$%&'()*+,-./:;<=>?@[\]^_`{|}~), from both ends.
    .section .text.bi_peel,"ax",@progbits
    .globl bi_peel
bi_peel:
    cmp QWORD PTR [rdi], TAG_TEXT
    jne .Lbi_peel_wants
    push rbx
    mov rbx, QWORD PTR [rdi + 8]
    lea rdi, [rbx + 8]
    mov rsi, QWORD PTR [rbx]
    call txt_peel_bounds              # rax = first byte kept, rdx = the byte after the last
    mov rsi, rdx
    sub rsi, rax
    lea rdi, [rbx + rax + 8]
    call p_text_from
    mov rdx, rax
    mov eax, TAG_TEXT
    pop rbx
    ret
.Lbi_peel_wants:
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    jmp txt_want_text

# bi_split(args, n, name): a list of pieces of a text.
#   split(t)        the pieces between runs of White_Space (no empty pieces)
#   split(t, sep)   the pieces between matches of sep, empty pieces included
#                   ("a,,b" gives ["a", "", "b"]); an empty sep gives the characters
    .section .text.bi_split,"ax",@progbits
    .globl bi_split
bi_split:
    cmp QWORD PTR [rdi], TAG_TEXT
    jne .Lbi_split_want0
    cmp rsi, 1
    je .Lbi_split_words
    cmp QWORD PTR [rdi + 16], TAG_TEXT
    jne .Lbi_split_want1
    push rbx                          # three pushes: aligned for the calls below
    push r12
    push r13
    mov rbx, QWORD PTR [rdi + 8]      # the text
    mov r12, QWORD PTR [rdi + 24]     # the separator
    cmp QWORD PTR [r12], 0
    jne .Lbi_split_by_sep
    mov rdi, rbx                      # an empty separator: every character is a piece
    call p_text_chars
    jmp .Lbi_split_list_done
.Lbi_split_by_sep:
    mov rdi, rbx
    mov rsi, r12
    call txt_split_sep                # rax = the list
.Lbi_split_list_done:
    mov rdx, rax
    mov eax, TAG_LIST
    pop r13
    pop r12
    pop rbx
    ret
.Lbi_split_words:
    sub rsp, 8
    mov rdi, QWORD PTR [rdi + 8]
    call txt_split_space              # rax = the list
    mov rdx, rax
    mov eax, TAG_LIST
    add rsp, 8
    ret
.Lbi_split_want0:
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    jmp txt_want_text
.Lbi_split_want1:
    mov rsi, QWORD PTR [rdi + 24]
    mov rdi, QWORD PTR [rdi + 16]
    jmp txt_want_text

# bi_join(args, n, name): every item (shown the way say shows it) mashed together with sep.
# Also called as 'mash'. The first argument must be a list, the separator text (default "").
    .section .text.bi_join,"ax",@progbits
    .globl bi_join
bi_join:
    push rbx                          # five pushes: aligned for the calls below
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi                      # the arguments
    mov r13, rdx                      # the name
    mov r14, rsi                      # how many arguments
    cmp QWORD PTR [r12], TAG_LIST
    jne .Lbi_join_want_list
    lea r15, [rip + p_txt_empty]      # the default separator is empty
    cmp r14, 1
    jbe .Lbi_join_go
    cmp QWORD PTR [r12 + 16], TAG_TEXT
    jne .Lbi_join_want_sep
    mov r15, QWORD PTR [r12 + 24]     # the separator the program gave
.Lbi_join_go:
    mov rdi, QWORD PTR [r12 + 8]      # the list
    mov rsi, r15                      # the separator
    call txt_join_items               # rax = the joined text
    mov rdx, rax
    mov eax, TAG_TEXT
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Lbi_join_want_list:
    mov rdi, QWORD PTR [r12]
    mov rsi, QWORD PTR [r12 + 8]
    mov rdx, r13
    jmp txt_want_list
.Lbi_join_want_sep:
    mov rdi, QWORD PTR [r12 + 16]
    mov rsi, QWORD PTR [r12 + 24]
    mov rdx, r13
    jmp txt_want_text

# bi_contains(args, n, name): contains(x, v) is "v in x", so it is p_in(v, x): the value
# comes first and the container second, the same way "in" works in the interpreter.
# The truth it gives back, and any error (from rt_ops.s), are passed straight on.
    .section .text.bi_contains,"ax",@progbits
    .globl bi_contains
bi_contains:
    mov rcx, QWORD PTR [rdi + 8]      # the container x: payload into rcx (2nd value of p_in)
    mov rdx, QWORD PTR [rdi]          # the container x: tag into rdx
    mov rsi, QWORD PTR [rdi + 24]     # the value v: payload into rsi (1st value of p_in)
    mov rdi, QWORD PTR [rdi + 16]     # the value v: tag into rdi (last: rdi was the base)
    jmp p_in

# bi_replace(args, n, name): every match of old in t becomes new. All three must be text.
#   replace("abc", "", "-") is "-a-b-c-", like Rust's str::replace.
    .section .text.bi_replace,"ax",@progbits
    .globl bi_replace
bi_replace:
    push rbx                          # five pushes: aligned for the calls below
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi                      # the arguments
    mov r13, rdx                      # the name
    cmp QWORD PTR [r12], TAG_TEXT
    jne .Lbi_replace_want0
    cmp QWORD PTR [r12 + 16], TAG_TEXT
    jne .Lbi_replace_want1
    cmp QWORD PTR [r12 + 32], TAG_TEXT
    jne .Lbi_replace_want2
    mov rdi, QWORD PTR [r12 + 8]      # the text
    mov rsi, QWORD PTR [r12 + 24]     # what to look for
    mov rdx, QWORD PTR [r12 + 40]     # what to put in its place
    call txt_replace                  # rax = the new text
    mov rdx, rax
    mov eax, TAG_TEXT
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Lbi_replace_want0:
    mov rdi, QWORD PTR [r12]
    mov rsi, QWORD PTR [r12 + 8]
    jmp .Lbi_replace_want
.Lbi_replace_want1:
    mov rdi, QWORD PTR [r12 + 16]
    mov rsi, QWORD PTR [r12 + 24]
    jmp .Lbi_replace_want
.Lbi_replace_want2:
    mov rdi, QWORD PTR [r12 + 32]
    mov rsi, QWORD PTR [r12 + 40]
.Lbi_replace_want:
    mov rdx, r13
    jmp txt_want_text

# bi_starts_with(args, n, name): is p at the start of t? (both text)
    .section .text.bi_starts_with,"ax",@progbits
    .globl bi_starts_with
bi_starts_with:
    cmp QWORD PTR [rdi], TAG_TEXT
    jne .Lbi_starts_with_want0
    cmp QWORD PTR [rdi + 16], TAG_TEXT
    jne .Lbi_starts_with_want1
    sub rsp, 8
    mov rsi, QWORD PTR [rdi + 24]     # the prefix
    mov rdi, QWORD PTR [rdi + 8]      # the text
    xor edx, edx                      # 0: a prefix
    call txt_affix                    # eax = 1 when it matches
    mov edx, eax
    mov eax, TAG_TRUTH
    add rsp, 8
    ret
.Lbi_starts_with_want0:
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]          # rdx still holds the name
    jmp txt_want_text
.Lbi_starts_with_want1:
    mov rsi, QWORD PTR [rdi + 24]
    mov rdi, QWORD PTR [rdi + 16]
    jmp txt_want_text

# bi_ends_with(args, n, name): is p at the end of t? (both text)
    .section .text.bi_ends_with,"ax",@progbits
    .globl bi_ends_with
bi_ends_with:
    cmp QWORD PTR [rdi], TAG_TEXT
    jne .Lbi_ends_with_want0
    cmp QWORD PTR [rdi + 16], TAG_TEXT
    jne .Lbi_ends_with_want1
    sub rsp, 8
    mov rsi, QWORD PTR [rdi + 24]     # the suffix
    mov rdi, QWORD PTR [rdi + 8]      # the text
    mov edx, 1                        # 1: a suffix
    call txt_affix
    mov edx, eax
    mov eax, TAG_TRUTH
    add rsp, 8
    ret
.Lbi_ends_with_want0:
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    jmp txt_want_text
.Lbi_ends_with_want1:
    mov rsi, QWORD PTR [rdi + 24]
    mov rdi, QWORD PTR [rdi + 16]
    jmp txt_want_text

# bi_chars(args, n, name): the text as a list of one-character texts: one character per chip
# (also called 'chips').
    .section .text.bi_chars,"ax",@progbits
    .globl bi_chars
bi_chars:
    cmp QWORD PTR [rdi], TAG_TEXT
    jne .Lbi_chars_wants
    sub rsp, 8
    mov rdi, QWORD PTR [rdi + 8]
    call p_text_chars                 # rax = the list
    mov rdx, rax
    mov eax, TAG_LIST
    add rsp, 8
    ret
.Lbi_chars_wants:
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    jmp txt_want_text

# bi_index_of(args, n, name): where x has v, or -1.
#   list: the position of the first item equal to v.
#   text: the CHARACTER position of the first match of v (v must be text).
#   anything else: "'index_of' works on lists and text, not <desc>."
    .section .text.bi_index_of,"ax",@progbits
    .globl bi_index_of
bi_index_of:
    push rbx                          # five pushes: aligned for the calls below
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi                      # the arguments
    mov r13, rdx                      # the name
    cmp QWORD PTR [r12], TAG_LIST
    je .Lbi_index_of_list
    cmp QWORD PTR [r12], TAG_TEXT
    je .Lbi_index_of_text
    lea rdi, [rip + t_txt_name_index_of]
    mov rsi, QWORD PTR [r12]
    mov rdx, QWORD PTR [r12 + 8]
    jmp txt_fail_works
.Lbi_index_of_list:
    mov rbx, QWORD PTR [r12 + 8]      # the list
    xor r14d, r14d                    # the position we are looking at
.Lbi_index_of_list_loop:
    cmp r14, QWORD PTR [rbx + LIST_LEN]
    jae .Lbi_index_of_none
    mov rax, r14
    shl rax, 4
    add rax, QWORD PTR [rbx + LIST_ITEMS]
    mov rdi, QWORD PTR [rax]          # the item's tag
    mov rsi, QWORD PTR [rax + 8]      # the item's payload
    mov rdx, QWORD PTR [r12 + 16]     # the value we look for
    mov rcx, QWORD PTR [r12 + 24]
    call p_values_equal               # eax = 1 when they are equal
    test eax, eax
    jnz .Lbi_index_of_found_list
    inc r14
    jmp .Lbi_index_of_list_loop
.Lbi_index_of_found_list:
    mov rdx, r14
    jmp .Lbi_index_of_int
.Lbi_index_of_text:
    cmp QWORD PTR [r12 + 16], TAG_TEXT
    jne .Lbi_index_of_want_needle
    mov rbx, QWORD PTR [r12 + 8]      # the text
    mov rdi, rbx
    mov rsi, QWORD PTR [r12 + 24]     # what to look for
    xor edx, edx                      # search from the start
    call p_text_find                  # rax = byte offset of the match, or -1
    cmp rax, -1
    je .Lbi_index_of_none
    mov rsi, rax                      # the bytes before the match...
    lea rdi, [rbx + 8]
    call p_utf8_count                 # ...counted in characters
    mov rdx, rax
    jmp .Lbi_index_of_int
.Lbi_index_of_want_needle:
    mov rdi, QWORD PTR [r12 + 16]
    mov rsi, QWORD PTR [r12 + 24]
    mov rdx, r13
    jmp txt_want_text
.Lbi_index_of_none:
    mov rdx, -1
.Lbi_index_of_int:
    mov eax, TAG_INT
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# bi_slice(args, n, name): the items (or characters) from position "from" up to, not
# including, position "to". Negative positions count from the end; the ends are clamped.
# The checks come in the interpreter's order: 'from' must be a whole number, then the thing
# must be a list or text, then 'to' (if given) must be a whole number. 'to' defaults to the
# length. So slice(5, 1) fails with "works on lists and text", and slice(5, "x") fails
# with the 'from' message.
    .section .text.bi_slice,"ax",@progbits
    .globl bi_slice
bi_slice:
    push rbx                          # five pushes, then two spill slots: aligned
    push r12
    push r13
    push r14
    push r15
    sub rsp, 16                       # [rsp] = from, [rsp + 8] = to
    mov r12, rdi                      # the arguments
    mov r13, rdx                      # the name
    mov r14, rsi                      # how many arguments
    cmp QWORD PTR [r12 + 16], TAG_INT
    jne .Lbi_slice_want_from
    mov rax, QWORD PTR [r12 + 24]
    mov QWORD PTR [rsp], rax          # from
    cmp QWORD PTR [r12], TAG_LIST
    je .Lbi_slice_list
    cmp QWORD PTR [r12], TAG_TEXT
    jne .Lbi_slice_bad
    mov rbx, QWORD PTR [r12 + 8]      # the text
    lea rdi, [rbx + 8]
    mov rsi, QWORD PTR [rbx]
    call p_utf8_count
    mov r15, rax                      # r15 = the length, in characters
    jmp .Lbi_slice_to
.Lbi_slice_list:
    mov rbx, QWORD PTR [r12 + 8]      # the list
    mov r15, QWORD PTR [rbx + LIST_LEN]
.Lbi_slice_to:
    mov rax, r15                      # the default 'to' is the length
    cmp r14, 2
    jbe .Lbi_slice_have_to
    cmp QWORD PTR [r12 + 32], TAG_INT
    jne .Lbi_slice_want_to
    mov rax, QWORD PTR [r12 + 40]
.Lbi_slice_have_to:
    mov QWORD PTR [rsp + 8], rax      # to
    mov rdi, QWORD PTR [rsp]
    mov rsi, r15
    call txt_fix_index                # rax = the start, clamped to 0..len
    mov r14, rax                      # r14 = s
    mov rdi, QWORD PTR [rsp + 8]
    mov rsi, r15
    call txt_fix_index                # rax = the end, clamped to 0..len
    cmp rax, r14
    jae .Lbi_slice_end_ok
    mov rax, r14                      # an end before the start means an empty slice
.Lbi_slice_end_ok:
    mov r15, rax                      # r15 = e
    cmp QWORD PTR [r12], TAG_LIST
    jne .Lbi_slice_text
    # a list: copy the items s .. e-1 into a new list
    mov rdi, QWORD PTR [rbx + LIST_ITEMS]
    mov rax, r14
    shl rax, 4
    add rdi, rax                      # the first item we want
    mov rsi, r15
    sub rsi, r14                      # how many of them
    call p_list_from                  # (rax, rdx) = the new list value
    jmp .Lbi_slice_ret
.Lbi_slice_text:
    # a text: find where characters s and e start, in bytes, and copy the bytes between
    lea rdi, [rbx + 8]
    mov rsi, QWORD PTR [rbx]
    mov rdx, r14
    call p_utf8_offset                # rax = byte offset of character s
    mov QWORD PTR [rsp + 8], rax      # (the 'to' slot is free now)
    lea rdi, [rbx + 8]
    mov rsi, QWORD PTR [rbx]
    mov rdx, r15
    call p_utf8_offset                # rax = byte offset of character e
    mov rsi, rax
    mov rcx, QWORD PTR [rsp + 8]      # the byte offset of character s
    sub rsi, rcx                      # how many bytes the slice has
    lea rdi, [rbx + rcx + 8]          # where the slice starts
    call p_text_from
    mov rdx, rax
    mov eax, TAG_TEXT
.Lbi_slice_ret:
    add rsp, 16
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Lbi_slice_bad:
    lea rdi, [rip + t_txt_name_slice]
    mov rsi, QWORD PTR [r12]
    mov rdx, QWORD PTR [r12 + 8]
    jmp txt_fail_works
.Lbi_slice_want_from:
    mov rdi, QWORD PTR [r12 + 16]
    mov rsi, QWORD PTR [r12 + 24]
    mov rdx, r13
    jmp txt_want_int
.Lbi_slice_want_to:
    mov rdi, QWORD PTR [r12 + 32]
    mov rsi, QWORD PTR [r12 + 40]
    mov rdx, r13
    jmp txt_want_int

# bi_reverse(args, n, name): a NEW list with the items backwards, or the characters of a
# text backwards (by character, so accents and emoji stay whole).
    .section .text.bi_reverse,"ax",@progbits
    .globl bi_reverse
bi_reverse:
    cmp QWORD PTR [rdi], TAG_LIST
    je .Lbi_reverse_list
    cmp QWORD PTR [rdi], TAG_TEXT
    jne .Lbi_reverse_bad
    push rbx                          # four pushes and one slot: aligned for the calls
    push r12
    push r13
    push r14
    sub rsp, 8
    mov rbx, QWORD PTR [rdi + 8]      # the old text
    mov r12, QWORD PTR [rbx]          # its length in bytes
    mov rdi, r12
    call p_text_new                   # the new text: same number of bytes
    mov r13, rax
    xor r14d, r14d                    # r14 = where the next character of the old text starts
.Lbi_reverse_text_loop:
    cmp r14, r12
    jae .Lbi_reverse_text_done
    lea rdi, [rbx + r14 + 8]
    mov rsi, r12
    sub rsi, r14
    call p_utf8_decode                # edx = how many bytes this character has
    mov r8d, edx
    mov ecx, edx                      # rcx = the count for rep movsb
    # the character goes to the mirror position: len - start - its length
    lea rdi, [r13 + 8]
    mov rax, r12
    sub rax, r14
    sub rax, r8
    add rdi, rax
    lea rsi, [rbx + r14 + 8]
    rep movsb
    add r14, r8
    jmp .Lbi_reverse_text_loop
.Lbi_reverse_text_done:
    mov rdx, r13
    mov eax, TAG_TEXT
    add rsp, 8
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Lbi_reverse_list:
    push rbx                          # three pushes: aligned for the call below
    push r12
    push r13
    mov rbx, QWORD PTR [rdi + 8]      # the old list
    mov rdi, QWORD PTR [rbx + LIST_LEN]
    call p_list_new                   # the new list, with room for all the items
    mov r12, rax
    mov rdx, QWORD PTR [rbx + LIST_LEN]     # rdx = how many items
    mov rsi, QWORD PTR [rbx + LIST_ITEMS]   # the old items
    mov rdi, QWORD PTR [r12 + LIST_ITEMS]   # the new items
    xor ecx, ecx                      # rcx = the index in the old list
.Lbi_reverse_list_loop:
    cmp rcx, rdx
    jae .Lbi_reverse_list_done
    mov rax, rdx
    dec rax
    sub rax, rcx                      # the mirror index: n - 1 - i
    shl rax, 4
    mov r8, rcx
    shl r8, 4
    mov r9, QWORD PTR [rsi + r8]      # copy the 16-byte item
    mov r10, QWORD PTR [rsi + r8 + 8]
    mov QWORD PTR [rdi + rax], r9
    mov QWORD PTR [rdi + rax + 8], r10
    inc rcx
    jmp .Lbi_reverse_list_loop
.Lbi_reverse_list_done:
    mov QWORD PTR [r12 + LIST_LEN], rdx
    mov rdx, r12
    mov eax, TAG_LIST
    pop r13
    pop r12
    pop rbx
    ret
.Lbi_reverse_bad:
    mov rsi, QWORD PTR [rdi]          # the tag
    mov rdx, QWORD PTR [rdi + 8]      # the payload
    lea rdi, [rip + t_txt_name_reverse]
    jmp txt_fail_works

# ==================================================================================
#  The helpers the built-ins share
# ==================================================================================

# p_text_upper(rdi = text) -> rax = a new text in capitals (see txt_map_case)
    .section .text.p_text_upper,"ax",@progbits
    .globl p_text_upper
p_text_upper:
    xor esi, esi                      # mode 0: upper
    jmp txt_map_case

# p_text_lower(rdi = text) -> rax = a new text in small letters (see txt_map_case)
    .section .text.p_text_lower,"ax",@progbits
    .globl p_text_lower
p_text_lower:
    mov esi, 1                        # mode 1: lower
    jmp txt_map_case

# p_text_chars(rdi = text) -> rax = a new list with one text per character.
    .section .text.p_text_chars,"ax",@progbits
    .globl p_text_chars
p_text_chars:
    push rbx                          # five pushes: aligned for the calls below
    push r12
    push r13
    push r14
    push r15
    mov r12, QWORD PTR [rdi]          # r12 = length in bytes
    lea r13, [rdi + 8]                # r13 = the bytes
    mov rdi, r13
    mov rsi, r12
    call p_utf8_count                 # how many characters there are
    mov rdi, rax
    call p_list_new                   # an empty list with room for all of them
    mov rbx, rax
    xor r14d, r14d                    # r14 = byte offset of the next character
.Lp_text_chars_loop:
    cmp r14, r12
    jae .Lp_text_chars_done
    lea rdi, [r13 + r14]
    mov rsi, r12
    sub rsi, r14
    call p_utf8_decode                # edx = how many bytes this character has
    mov r15d, edx
    lea rdi, [r13 + r14]
    mov rsi, r15
    call p_text_from                  # a text object holding just this character
    mov rdi, rbx
    mov esi, TAG_TEXT
    mov rdx, rax
    call p_list_push
    add r14, r15
    jmp .Lp_text_chars_loop
.Lp_text_chars_done:
    mov rax, rbx
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# txt_want_text / txt_want_list / txt_want_int (rdi = tag, rsi = payload, rdx = the name):
# "'<name>' wants text, but got <desc>." (and the list / whole number versions). Never returns.
    .section .text.txt_want_text,"ax",@progbits
txt_want_text:
    lea rcx, [rip + p_txt_k_text]
    jmp txt_want

    .section .text.txt_want_list,"ax",@progbits
txt_want_list:
    lea rcx, [rip + p_txt_k_list]
    jmp txt_want

    .section .text.txt_want_int,"ax",@progbits
txt_want_int:
    lea rcx, [rip + p_txt_k_int]
    jmp txt_want

# txt_want(rdi = tag, rsi = payload, rdx = the name, rcx = the kind text). Never returns.
# p_fail_wants takes (name, kind, tag, payload), so the registers are shuffled.
    .section .text.txt_want,"ax",@progbits
txt_want:
    mov r8, rdi
    mov r9, rsi
    mov rdi, rdx
    mov rsi, rcx
    mov rdx, r8
    mov rcx, r9
    jmp p_fail_wants

# txt_fail_works(rdi = the name text, rsi = tag, rdx = payload). Never returns.
# Says: "'<name>' works on lists and text, not <desc>."
    .section .text.txt_fail_works,"ax",@progbits
txt_fail_works:
    and rsp, -16
    mov r12, rsi                      # the tag
    mov r13, rdx                      # the payload
    mov r14, rdi                      # the name
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    mov esi, 0x27                     # the quote mark '
    call sb_byte
    mov rdi, rbx
    mov rsi, r14
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + t_txt_works_mid]
    call sb_text
    mov rdi, rbx
    call sb_finish                    # the head of the message
    mov rdi, rax
    mov rsi, r12
    mov rdx, r13
    lea rcx, [rip + t_txt_dot]
    xor r8d, r8d                      # no hint
    jmp p_fail_msg3

# txt_fix_index(rdi = index, rsi = length) -> rax = the index as a position, clamped to 0..len.
# A negative index counts back from the end: -1 is the last position, len - 1.
    .section .text.txt_fix_index,"ax",@progbits
txt_fix_index:
    mov rax, rdi
    test rdi, rdi
    jns .Ltxt_fix_index_low
    add rax, rsi
.Ltxt_fix_index_low:
    test rax, rax
    jns .Ltxt_fix_index_high
    xor eax, eax                      # still before the start: use 0
.Ltxt_fix_index_high:
    cmp rax, rsi
    jle .Ltxt_fix_index_done
    mov rax, rsi                      # past the end: use the length
.Ltxt_fix_index_done:
    ret

# txt_bytes_eq(rdi = bytes, rsi = other bytes, rdx = length) -> eax = 1 when all bytes match
    .section .text.txt_bytes_eq,"ax",@progbits
txt_bytes_eq:
    xor ecx, ecx
.Ltxt_bytes_eq_loop:
    cmp rcx, rdx
    jae .Ltxt_bytes_eq_yes
    movzx eax, BYTE PTR [rdi + rcx]
    cmp al, BYTE PTR [rsi + rcx]
    jne .Ltxt_bytes_eq_no
    inc rcx
    jmp .Ltxt_bytes_eq_loop
.Ltxt_bytes_eq_yes:
    mov eax, 1
    ret
.Ltxt_bytes_eq_no:
    xor eax, eax
    ret

# txt_affix(rdi = text, rsi = part, edx = 0 for a prefix, 1 for a suffix) -> eax = 1 on a match
    .section .text.txt_affix,"ax",@progbits
txt_affix:
    mov rcx, QWORD PTR [rsi]          # how long the part is
    mov r8, QWORD PTR [rdi]           # how long the text is
    cmp rcx, r8
    ja .Ltxt_affix_no                 # a longer part cannot match
    xor r9d, r9d                      # a prefix starts at byte 0
    test edx, edx
    jz .Ltxt_affix_here
    mov r9, r8
    sub r9, rcx                       # a suffix starts at len - part length
.Ltxt_affix_here:
    lea rdi, [rdi + r9 + 8]           # the text's bytes from there
    lea rsi, [rsi + 8]                # the part's bytes
    mov rdx, rcx
    jmp txt_bytes_eq
.Ltxt_affix_no:
    xor eax, eax
    ret

# txt_split_space(rdi = text) -> rax = a new list of the words:
# the pieces between runs of White_Space, empty pieces left out (Rust split_whitespace).
    .section .text.txt_split_space,"ax",@progbits
txt_split_space:
    push rbx                          # five pushes: aligned for the calls below
    push r12
    push r13
    push r14
    push r15
    mov r12, QWORD PTR [rdi]          # r12 = length in bytes
    lea r13, [rdi + 8]                # r13 = the bytes
    xor edi, edi
    call p_list_new
    mov rbx, rax                      # rbx = the list of words
    xor r14d, r14d                    # r14 = where we are
.Ltxt_split_space_skip:
    cmp r14, r12
    jae .Ltxt_split_space_done
    lea rdi, [r13 + r14]
    mov rsi, r12
    sub rsi, r14
    call txt_char_white               # eax = 1 for White_Space, edx = its length
    test eax, eax
    jz .Ltxt_split_space_word         # not White_Space: a word starts here
    add r14, rdx
    jmp .Ltxt_split_space_skip
.Ltxt_split_space_word:
    mov r15, r14                      # r15 = where the word starts
.Ltxt_split_space_scan:
    cmp r14, r12
    jae .Ltxt_split_space_piece
    lea rdi, [r13 + r14]
    mov rsi, r12
    sub rsi, r14
    call txt_char_white
    test eax, eax
    jnz .Ltxt_split_space_piece       # White_Space: the word ends here
    add r14, rdx
    jmp .Ltxt_split_space_scan
.Ltxt_split_space_piece:
    lea rdi, [r13 + r15]              # the word's bytes
    mov rsi, r14
    sub rsi, r15                      # its length
    call p_text_from
    mov rdi, rbx
    mov esi, TAG_TEXT
    mov rdx, rax
    call p_list_push
    jmp .Ltxt_split_space_skip
.Ltxt_split_space_done:
    mov rax, rbx
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# txt_char_white(rdi = the character's bytes, rsi = bytes left) -> eax = 1 if it is White_Space,
# edx = how many bytes the character has
    .section .text.txt_char_white,"ax",@progbits
txt_char_white:
    push rbx                          # one push: aligned for the calls below
    call p_utf8_decode                # eax = code point, edx = its length
    mov ebx, edx                      # keep the length
    mov edi, eax
    call p_is_white                   # eax = 1 for White_Space
    mov edx, ebx
    pop rbx
    ret

# txt_char_peel(rdi = the character's bytes, rsi = bytes left) -> eax = 1 if it is peeled
# (White_Space or ASCII punctuation), edx = how many bytes the character has
    .section .text.txt_char_peel,"ax",@progbits
txt_char_peel:
    push rbx                          # one push: aligned for the calls below
    call p_utf8_decode                # eax = code point, edx = its length
    mov ebx, edx
    mov edi, eax
    call txt_is_peel
    mov edx, ebx
    pop rbx
    ret

# txt_is_peel(edi = code point) -> eax = 1 for White_Space or ASCII punctuation
    .section .text.txt_is_peel,"ax",@progbits
txt_is_peel:
    push rbx                          # one push: aligned for the call below
    mov ebx, edi                      # keep the code point
    call p_is_white
    test eax, eax
    jnz .Ltxt_is_peel_yes
    # ASCII punctuation is four runs: 0x21-0x2F, 0x3A-0x40, 0x5B-0x60 and 0x7B-0x7E
    # (each test is "is it inside the run": subtract the first, compare with the run's width)
    lea ecx, [rbx - 0x21]
    cmp ecx, 0x0E
    jbe .Ltxt_is_peel_yes
    lea ecx, [rbx - 0x3A]
    cmp ecx, 0x06
    jbe .Ltxt_is_peel_yes
    lea ecx, [rbx - 0x5B]
    cmp ecx, 0x05
    jbe .Ltxt_is_peel_yes
    lea ecx, [rbx - 0x7B]
    cmp ecx, 0x03
    jbe .Ltxt_is_peel_yes
    xor eax, eax
    jmp .Ltxt_is_peel_out
.Ltxt_is_peel_yes:
    mov eax, 1
.Ltxt_is_peel_out:
    pop rbx
    ret

# txt_peel_bounds(rdi = bytes, rsi = length) -> rax = the first byte kept, rdx = the byte after
# the last one kept. Like p_trim_bounds, but it also peels ASCII punctuation (see txt_is_peel).
    .section .text.txt_peel_bounds,"ax",@progbits
txt_peel_bounds:
    push rbx                          # five pushes: aligned for the calls below
    push r12
    push r13
    push r14
    push r15
    mov rbx, rdi                      # the bytes
    mov r12, rsi                      # the length
    xor r13d, r13d                    # r13 = the first byte kept
.Ltxt_peel_bounds_front:
    cmp r13, r12
    jae .Ltxt_peel_bounds_back_start
    lea rdi, [rbx + r13]
    mov rsi, r12
    sub rsi, r13
    call txt_char_peel                # eax = 1 when peeled, edx = its length
    test eax, eax
    jz .Ltxt_peel_bounds_back_start
    add r13, rdx
    jmp .Ltxt_peel_bounds_front
.Ltxt_peel_bounds_back_start:
    mov r14, r12                      # r14 = the byte after the last one kept
.Ltxt_peel_bounds_back:
    cmp r14, r13
    jbe .Ltxt_peel_bounds_done
    mov r15, r14                      # walk back to the start of the last character
.Ltxt_peel_bounds_find:
    dec r15
    movzx eax, BYTE PTR [rbx + r15]
    and eax, 0xC0
    cmp eax, 0x80
    je .Ltxt_peel_bounds_find
    lea rdi, [rbx + r15]
    mov rsi, r14
    sub rsi, r15
    call txt_char_peel
    test eax, eax
    jz .Ltxt_peel_bounds_done
    mov r14, r15
    jmp .Ltxt_peel_bounds_back
.Ltxt_peel_bounds_done:
    mov rax, r13
    mov rdx, r14
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# txt_split_sep(rdi = text, rsi = separator, not empty) -> rax = a new list of the pieces,
# empty pieces included (Rust str::split): "a,,b" gives ["a", "", "b"], "" gives [""].
    .section .text.txt_split_sep,"ax",@progbits
txt_split_sep:
    push rbx                          # five pushes: aligned for the calls below
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi                      # the text
    mov r13, rsi                      # the separator
    xor edi, edi
    call p_list_new
    mov rbx, rax                      # rbx = the list of pieces
    xor r14d, r14d                    # r14 = where the current piece starts
    xor r15d, r15d                    # r15 = where to look for the next separator
.Ltxt_split_sep_find:
    mov rdi, r12
    mov rsi, r13
    mov rdx, r15
    call p_text_find                  # rax = where the next separator starts, or -1
    cmp rax, -1
    je .Ltxt_split_sep_last
    mov r15, rax
    lea rdi, [r12 + r14 + 8]          # the piece: from its start up to the separator
    mov rsi, r15
    sub rsi, r14
    call p_text_from
    mov rdi, rbx
    mov esi, TAG_TEXT
    mov rdx, rax
    call p_list_push
    add r15, QWORD PTR [r13]          # step over the separator
    mov r14, r15
    jmp .Ltxt_split_sep_find
.Ltxt_split_sep_last:
    lea rdi, [r12 + r14 + 8]          # the rest of the text (may be empty)
    mov rsi, QWORD PTR [r12]
    sub rsi, r14
    call p_text_from
    mov rdi, rbx
    mov esi, TAG_TEXT
    mov rdx, rax
    call p_list_push
    mov rax, rbx
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# txt_join_items(rdi = list, rsi = separator text) -> rax = the items shown the way say shows
# them (text as it is, lists in brackets), with the separator between them.
    .section .text.txt_join_items,"ax",@progbits
txt_join_items:
    push rbx                          # four pushes and a slot: aligned for the calls below
    push r12
    push r13
    push r14
    sub rsp, 8
    mov rbx, rdi                      # the list
    mov r12, rsi                      # the separator
    call sb_new
    mov r13, rax                      # the builder
    xor r14d, r14d                    # the index of the next item
.Ltxt_join_items_loop:
    cmp r14, QWORD PTR [rbx + LIST_LEN]
    jae .Ltxt_join_items_done
    test r14, r14
    jz .Ltxt_join_items_item
    mov rdi, r13
    mov rsi, r12
    call sb_text                      # a separator before every item but the first
.Ltxt_join_items_item:
    mov rax, r14
    shl rax, 4
    add rax, QWORD PTR [rbx + LIST_ITEMS]
    mov rdi, r13
    mov rsi, QWORD PTR [rax]          # the item's tag
    mov rdx, QWORD PTR [rax + 8]      # the item's payload
    call sb_value
    inc r14
    jmp .Ltxt_join_items_loop
.Ltxt_join_items_done:
    mov rdi, r13
    call sb_finish
    add rsp, 8
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# txt_replace(rdi = text, rsi = old, rdx = new) -> rax = the new text.
# A non-empty old: split by it and join with new. An empty old: new goes before every
# character and at the end (Rust: "abc" -> "-a-b-c-", "" -> "-").
    .section .text.txt_replace,"ax",@progbits
txt_replace:
    push rbx                          # five pushes: aligned for the calls below
    push r12
    push r13
    push r14
    push r15
    mov rbx, rdi                      # the text
    mov r12, rsi                      # old
    mov r13, rdx                      # new
    cmp QWORD PTR [r12], 0
    jne .Ltxt_replace_split
    call sb_new
    mov r14, rax                      # the builder
    xor r15d, r15d                    # r15 = byte offset of the next character
.Ltxt_replace_empty_loop:
    mov rdi, r14
    mov rsi, r13
    call sb_text                      # new, in front of this position
    cmp r15, QWORD PTR [rbx]
    jae .Ltxt_replace_empty_done      # at the end: that was the last one
    mov rdi, r14
    lea rsi, [rbx + r15 + 8]          # the character at this position, copied as it is
    mov rdx, QWORD PTR [rbx]
    sub rdx, r15
    call txt_sb_char                  # rax = how many bytes it had
    add r15, rax
    jmp .Ltxt_replace_empty_loop
.Ltxt_replace_empty_done:
    mov rdi, r14
    call sb_finish
    jmp .Ltxt_replace_out
.Ltxt_replace_split:
    mov rdi, rbx
    mov rsi, r12
    call txt_split_sep                # rax = the pieces around old
    mov rdi, rax
    mov rsi, r13
    call txt_join_items               # rax = the pieces with new between them
.Ltxt_replace_out:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# txt_sb_char(rdi = builder, rsi = the character's bytes, rdx = bytes left) -> rax = the number
# of bytes it had. The character is copied into the builder as it is.
    .section .text.txt_sb_char,"ax",@progbits
txt_sb_char:
    push rbx                          # three pushes: aligned for the calls below
    push r12
    push r13
    mov rbx, rdi                      # the builder
    mov r12, rsi                      # the character's bytes
    mov rdi, rsi
    mov rsi, rdx
    call p_utf8_decode                # edx = how many bytes it has
    mov r13, rdx
    mov rdi, rbx
    mov rsi, r12
    mov rdx, r13
    call sb_bytes
    mov rax, r13
    pop r13
    pop r12
    pop rbx
    ret

# ----------------------------------------------------------------------------------
#  Case mapping: upper and lower. (rt_core's p_print uses these for yell and whisper.)
# ----------------------------------------------------------------------------------

# txt_map_case(rdi = text, esi = 0 for upper, 1 for lower) -> rax = a new text.
# ASCII letters are shifted by 32 right here (the fast path). Everything else goes
# through txt_case_char, which uses the baker's tables.
    .section .text.txt_map_case,"ax",@progbits
txt_map_case:
    push rbx                          # five pushes: aligned for the calls below
    push r12
    push r13
    push r14
    push r15
    mov rbx, rdi                      # the text
    mov r12, QWORD PTR [rbx]          # its length in bytes
    mov r13d, esi                     # the mode
    call sb_new
    mov r14, rax                      # the builder
    xor r15d, r15d                    # r15 = byte offset of the next character
.Ltxt_map_case_loop:
    cmp r15, r12
    jae .Ltxt_map_case_done
    movzx eax, BYTE PTR [rbx + r15 + 8]
    cmp eax, 0x80
    jae .Ltxt_map_case_wide           # not ASCII: the tables decide
    test r13d, r13d
    jnz .Ltxt_map_case_to_lower
    cmp eax, 'a'                      # upper: a-z becomes A-Z
    jb .Ltxt_map_case_put
    cmp eax, 'z'
    ja .Ltxt_map_case_put
    sub eax, 32
    jmp .Ltxt_map_case_put
.Ltxt_map_case_to_lower:              # lower: A-Z becomes a-z
    cmp eax, 'A'
    jb .Ltxt_map_case_put
    cmp eax, 'Z'
    ja .Ltxt_map_case_put
    add eax, 32
.Ltxt_map_case_put:
    mov rdi, r14
    mov esi, eax
    call sb_byte
    inc r15
    jmp .Ltxt_map_case_loop
.Ltxt_map_case_wide:
    mov rdi, r14                      # the builder
    lea rsi, [rbx + 8]                # the text's bytes
    mov rdx, r12                      # its length
    mov rcx, r15                      # where this character starts
    mov r8d, r13d                     # the mode
    call txt_case_char                # rax = how many bytes that character had
    add r15, rax
    jmp .Ltxt_map_case_loop
.Ltxt_map_case_done:
    mov rdi, r14
    call sb_finish
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# txt_case_char(rdi = builder, rsi = the text's bytes, rdx = the text's length,
#               rcx = where the character starts, r8d = mode 0 upper / 1 lower)
#   -> rax = how many bytes the character had.
# Looks the character up in p_upper_table / p_lower_table (made by the baker):
#   no entry        the character is copied as it is
#   a code point    that code point is written
#   a multi entry   a text object from p_upper_multi / p_lower_multi ("ß" -> "SS")
# Lower case also has the final sigma rule (see txt_sigma_is_final).
    .section .text.txt_case_char,"ax",@progbits
txt_case_char:
    push rbx                          # five pushes and a slot: aligned for the calls below
    push r12
    push r13
    push r14
    push r15
    sub rsp, 16                       # [rsp] = how many bytes this character has
    mov rbx, rdi                      # the builder
    mov r12, rsi                      # the text's bytes
    mov r13, rdx                      # the text's length
    mov r14, rcx                      # where this character starts
    mov r15d, r8d                     # the mode
    lea rdi, [r12 + r14]              # decode the character: eax = code point, edx = length
    mov rsi, r13
    sub rsi, r14
    call p_utf8_decode
    mov QWORD PTR [rsp], rdx
    cmp eax, 0x3A3                    # Greek capital sigma, lower case only
    jne .Ltxt_case_char_table
    test r15d, r15d
    jz .Ltxt_case_char_table
    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    call txt_sigma_is_final           # eax = 1 when it ends a word
    mov esi, 0x3C3                    # σ, the small sigma
    test eax, eax
    jz .Ltxt_case_char_sigma
    mov esi, 0x3C2                    # ς, the final sigma
.Ltxt_case_char_sigma:
    mov rdi, rbx
    call txt_put_cp
    mov eax, 2                        # the capital sigma is two bytes in UTF-8
    jmp .Ltxt_case_char_out
.Ltxt_case_char_table:
    mov esi, eax                      # the code point
    lea rdi, [rip + p_upper_table]
    test r15d, r15d
    jz .Ltxt_case_char_find
    lea rdi, [rip + p_lower_table]
.Ltxt_case_char_find:
    call txt_table_find               # rax = the mapping, or -1 when there is none
    cmp rax, -1
    je .Ltxt_case_char_keep
    cmp rax, 0x110000
    jae .Ltxt_case_char_multi
    mov rdi, rbx                      # one replacement code point
    mov esi, eax
    call txt_put_cp
    jmp .Ltxt_case_char_used
.Ltxt_case_char_multi:
    sub rax, 0x110000                 # an index into the multi-character results
    lea rdx, [rip + p_upper_multi]
    test r15d, r15d
    jz .Ltxt_case_char_multi_get
    lea rdx, [rip + p_lower_multi]
.Ltxt_case_char_multi_get:
    mov rsi, QWORD PTR [rdx + rax*8 + 8]    # the text object for that result
    mov rdi, rbx
    call sb_text
    jmp .Ltxt_case_char_used
.Ltxt_case_char_keep:
    mov rdi, rbx                      # no entry: the character stays as it is
    lea rsi, [r12 + r14]
    mov rdx, QWORD PTR [rsp]
    call sb_bytes
.Ltxt_case_char_used:
    mov rax, QWORD PTR [rsp]          # how many input bytes we used
.Ltxt_case_char_out:
    add rsp, 16
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# txt_put_cp(rdi = builder, esi = a code point) -> writes its UTF-8 bytes into the builder.
# 1 to 4 bytes: the lead byte says how many, then 10xxxxxx for each byte after it.
    .section .text.txt_put_cp,"ax",@progbits
txt_put_cp:
    sub rsp, 8                        # 8 bytes of scratch space, and the stack stays aligned
    cmp esi, 0x80
    jae .Ltxt_put_cp_wide
    call sb_byte                      # plain ASCII: one byte, no fuss
    jmp .Ltxt_put_cp_out
.Ltxt_put_cp_wide:
    cmp esi, 0x800
    jae .Ltxt_put_cp_three_up
    mov eax, esi                      # two bytes: 110xxxxx 10xxxxxx
    shr eax, 6
    or eax, 0xC0
    mov BYTE PTR [rsp], al
    mov eax, esi
    and eax, 0x3F
    or eax, 0x80
    mov BYTE PTR [rsp + 1], al
    mov edx, 2
    jmp .Ltxt_put_cp_bytes
.Ltxt_put_cp_three_up:
    cmp esi, 0x10000
    jae .Ltxt_put_cp_four
    mov eax, esi                      # three bytes: 1110xxxx 10xxxxxx 10xxxxxx
    shr eax, 12
    or eax, 0xE0
    mov BYTE PTR [rsp], al
    mov eax, esi
    shr eax, 6
    and eax, 0x3F
    or eax, 0x80
    mov BYTE PTR [rsp + 1], al
    mov eax, esi
    and eax, 0x3F
    or eax, 0x80
    mov BYTE PTR [rsp + 2], al
    mov edx, 3
    jmp .Ltxt_put_cp_bytes
.Ltxt_put_cp_four:
    mov eax, esi                      # four bytes: 11110xxx 10xxxxxx 10xxxxxx 10xxxxxx
    shr eax, 18
    or eax, 0xF0
    mov BYTE PTR [rsp], al
    mov eax, esi
    shr eax, 12
    and eax, 0x3F
    or eax, 0x80
    mov BYTE PTR [rsp + 1], al
    mov eax, esi
    shr eax, 6
    and eax, 0x3F
    or eax, 0x80
    mov BYTE PTR [rsp + 2], al
    mov eax, esi
    and eax, 0x3F
    or eax, 0x80
    mov BYTE PTR [rsp + 3], al
    mov edx, 4
.Ltxt_put_cp_bytes:
    mov rsi, rsp
    call sb_bytes                     # rdi = the builder, rdx = how many bytes
.Ltxt_put_cp_out:
    add rsp, 8
    ret

# txt_table_find(rdi = a case table, esi = code point) -> rax = the mapping, or -1.
# The table is ".quad count", then count entries of ".long code point, mapping", sorted by code point.
# This is a binary search.
    .section .text.txt_table_find,"ax",@progbits
txt_table_find:
    mov r8, QWORD PTR [rdi]           # r8 = how many entries (the end of the search range)
    xor edx, edx                      # rdx = the start of the search range
.Ltxt_table_find_try:
    cmp rdx, r8
    jae .Ltxt_table_find_none
    lea r9, [rdx + r8]
    shr r9, 1                         # r9 = the middle entry
    mov r10d, DWORD PTR [rdi + 8 + r9*8]        # its code point
    cmp r10d, esi
    je .Ltxt_table_find_hit
    jb .Ltxt_table_find_right         # it is smaller than ours: look to the right
    mov r8, r9                        # it is bigger: look to the left
    jmp .Ltxt_table_find_try
.Ltxt_table_find_right:
    lea rdx, [r9 + 1]
    jmp .Ltxt_table_find_try
.Ltxt_table_find_hit:
    mov eax, DWORD PTR [rdi + 8 + r9*8 + 4]     # its mapping
    ret
.Ltxt_table_find_none:
    mov rax, -1
    ret

# txt_in_ranges(rdi = a range table, esi = code point) -> eax = 1 when it is inside a range.
# The table is ".quad count", then count pairs of ".long first, last", sorted. Binary search.
    .section .text.txt_in_ranges,"ax",@progbits
txt_in_ranges:
    mov r8, QWORD PTR [rdi]           # r8 = how many ranges (the end of the search range)
    xor edx, edx                      # rdx = the start of the search range
.Ltxt_in_ranges_try:
    cmp rdx, r8
    jae .Ltxt_in_ranges_no
    lea r9, [rdx + r8]
    shr r9, 1                         # r9 = the middle range
    mov r10d, DWORD PTR [rdi + 8 + r9*8]        # its first code point
    cmp esi, r10d
    jb .Ltxt_in_ranges_left           # before this range
    mov r10d, DWORD PTR [rdi + 8 + r9*8 + 4]    # its last code point
    cmp esi, r10d
    ja .Ltxt_in_ranges_right          # after this range
    mov eax, 1
    ret
.Ltxt_in_ranges_left:
    mov r8, r9
    jmp .Ltxt_in_ranges_try
.Ltxt_in_ranges_right:
    lea rdx, [r9 + 1]
    jmp .Ltxt_in_ranges_try
.Ltxt_in_ranges_no:
    xor eax, eax
    ret

# txt_is_ignorable(edi = code point) -> eax = 1 for Case_Ignorable (see the tables above)
    .section .text.txt_is_ignorable,"ax",@progbits
txt_is_ignorable:
    mov esi, edi
    lea rdi, [rip + txt_ignorable_ranges]
    jmp txt_in_ranges

# txt_is_cased(edi = code point) -> eax = 1 for Cased (and not Case_Ignorable)
    .section .text.txt_is_cased,"ax",@progbits
txt_is_cased:
    mov esi, edi
    lea rdi, [rip + txt_cased_ranges]
    jmp txt_in_ranges

# txt_sigma_is_final(rdi = the text's bytes, rsi = its length, rdx = where the capital sigma
# starts) -> eax = 1 when the sigma must be the final ς.
# Rust's rule (Unicode Final_Sigma): look back past the Case_Ignorable characters; the first
# other character must be a cased letter. Then look forward past the Case_Ignorable
# characters after the sigma: no cased letter may follow. Both must hold.
    .section .text.txt_sigma_is_final,"ax",@progbits
txt_sigma_is_final:
    push rbx                          # three pushes: aligned for the calls below
    push r12
    push r13
    mov r12, rdi                      # the bytes
    mov r13, rsi                      # the length
    mov rbx, rdx                      # where the sigma starts
    mov rdi, r12
    mov rsi, rbx
    call txt_cased_before             # is a cased letter before it (marks aside)?
    test eax, eax
    jz .Ltxt_sigma_is_final_plain
    mov rdi, r12
    mov rsi, r13
    lea rdx, [rbx + 2]                # just after the sigma (it is two bytes)
    call txt_cased_after              # is a cased letter after it (marks aside)?
    xor eax, 1                        # final only when there is none
    jmp .Ltxt_sigma_is_final_out
.Ltxt_sigma_is_final_plain:
    xor eax, eax
.Ltxt_sigma_is_final_out:
    pop r13
    pop r12
    pop rbx
    ret

# txt_cased_before(rdi = bytes, rsi = position) -> eax = 1 when the first character before the
# position that is not Case_Ignorable is cased. Walks back one character at a time.
    .section .text.txt_cased_before,"ax",@progbits
txt_cased_before:
    push rbx                          # four pushes and a slot: aligned for the calls below
    push r12
    push r13
    push r14
    sub rsp, 8
    mov r12, rdi                      # the bytes
    mov rbx, rsi                      # the position: the characters that end here
.Ltxt_cased_before_next:
    test rbx, rbx
    jz .Ltxt_cased_before_none        # the start of the text: no letter before
    mov r13, rbx
    dec r13                           # the last byte of the character before
.Ltxt_cased_before_start:
    movzx eax, BYTE PTR [r12 + r13]
    and eax, 0xC0
    cmp eax, 0x80
    jne .Ltxt_cased_before_found      # not a continuation byte: a character starts here
    dec r13
    jmp .Ltxt_cased_before_start
.Ltxt_cased_before_found:
    lea rdi, [r12 + r13]
    mov rsi, rbx
    sub rsi, r13
    call p_utf8_decode                # eax = the code point
    mov r14d, eax
    mov edi, r14d
    call txt_is_ignorable
    test eax, eax
    jz .Ltxt_cased_before_decide      # not ignorable: this one decides
    mov rbx, r13                      # ignorable: skip it and look at the one before
    jmp .Ltxt_cased_before_next
.Ltxt_cased_before_decide:
    mov edi, r14d
    call txt_is_cased
    jmp .Ltxt_cased_before_out
.Ltxt_cased_before_none:
    xor eax, eax
.Ltxt_cased_before_out:
    add rsp, 8
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# txt_cased_after(rdi = bytes, rsi = length, rdx = position) -> eax = 1 when the first character
# from the position that is not Case_Ignorable is cased. Walks forward one character at a time.
    .section .text.txt_cased_after,"ax",@progbits
txt_cased_after:
    push rbx                          # four pushes and a slot: aligned for the calls below
    push r12
    push r13
    push r14
    sub rsp, 8                        # [rsp] = how many bytes the current character has
    mov r12, rdi                      # the bytes
    mov r13, rsi                      # the length
    mov rbx, rdx                      # the position
.Ltxt_cased_after_next:
    cmp rbx, r13
    jae .Ltxt_cased_after_none        # the end of the text: no letter after
    lea rdi, [r12 + rbx]
    mov rsi, r13
    sub rsi, rbx
    call p_utf8_decode                # eax = the code point, edx = its length
    mov r14d, eax
    mov QWORD PTR [rsp], rdx
    mov edi, r14d
    call txt_is_ignorable
    test eax, eax
    jz .Ltxt_cased_after_decide       # not ignorable: this one decides
    add rbx, QWORD PTR [rsp]          # ignorable: skip it
    jmp .Ltxt_cased_after_next
.Ltxt_cased_after_decide:
    mov edi, r14d
    call txt_is_cased
    jmp .Ltxt_cased_after_out
.Ltxt_cased_after_none:
    xor eax, eax
.Ltxt_cased_after_out:
    add rsp, 8
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# ===================================== end of the text part ==========================
