# Pure UTF-8 and HTML text width candidates

Core utf8_width_v1 defines scalar UTF-8 widths and octet admission without allocation. HTML-specific text escaping policy belongs in std, not generic core: html_text_width_v1 supplies byte expansion widths and a checked capacity step. It does not emit bytes, validate whole UTF-8 strings, sanitize HTML, or authorize buffer writes. Preserve the existing Spin renderer until a verified codec and owned output buffer are available. No attribute/URL/script escaping API.

The same module and guest fixture bytes are proposed in all four compiler repos. The guest directly imports both candidate namespaces; compiler module resolution and execution remain NOT_EXECUTED. The 31 assertions include malformed scalar/octet inputs, boundary widths, exact fit and signed-i64 boundary cases.

Host JS reference mirrors: 1112064 valid scalar widths independently compared against encodeURIComponent UTF-8 encoded byte counts, 2050 invalid scalar inputs; 298248 bounded capacity comparisons (-1..256 octets, used/capacity -1..32) against an independent replacement-length/addition oracle. These are model comparisons, not execution of these .atto modules. Local Z3 arithmetic model: five UNSAT queries, one SAT negative witness, source blob 3b96a55420b850778e9838fbdd96680294d6d67e; proof will be recorded in Spin #20. No runtime parity claim.
