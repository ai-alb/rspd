# v9.30
- Text scan: a photo or figure on a text page now stays whole in the picture layer, no longer cut into black patches. A page that is mostly picture keeps the plain shrink. The picture layer is smaller and has less ghost around the letters.
- Shrink scans now also shrink picture files (JPG, PNG, WebP and so on) used as pages: a picture with more pixels per inch than the cap, at the size it is drawn on its page, is scaled down and saved as JPEG when that is smaller. The page keeps its size and look. Pictures with transparency are left alone.
