# v9.31
- Shrink scans now also shrink picture files (JPG, PNG, WebP and so on) used as pages: a picture with more pixels per inch than the cap, at the size it is drawn on its page, is scaled down and saved as JPEG when that is smaller. The page keeps its size and look. Pictures with transparency are left alone.
- Shrink scans: a damaged or hostile PDF picture that would unpack to far more data than its size says is now left alone instead of filling the memory.
