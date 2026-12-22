{- | The architecture doc's example of a config's layout list, with
stand-in definitions so the example typechecks. The lines between the
snippet markers appear in docs/architecture.md exactly as written here.
-}
module LayoutList (layouts) where

import Data.List.NonEmpty (NonEmpty ((:|)))

data Layout = Layout

tall, full :: Layout
tall = Layout
full = Layout

mirror, noBorders :: Layout -> Layout
mirror = id
noBorders = id

ifWider :: Int -> Layout -> Layout -> Layout
ifWider _ wider _ = wider

-- snippet: layout-list
-- A config's layouts, from WMonad.Layout. A tag starts with the first.
layouts :: NonEmpty Layout
layouts = ifWider 1050 tall (mirror tall) :| [mirror tall, noBorders full]

-- end snippet
