{- | The architecture doc's sketch of where a window lives and how tiles
group, with stand-in types so the sketch typechecks. The lines between
the snippet markers appear in docs/architecture.md exactly as written
here.
-}
module WindowPlace (Place (..), Slot (..)) where

import Data.List.NonEmpty (NonEmpty)

data TagId

data Borrow

data ScratchName

data ScratchVis

data OutputId

data WindowId

data GroupId

data GroupLayout

data Stack a

-- snippet: window-place
-- A proposal, in an internal module.
data Place
    = Tagged !(NonEmpty TagId) !(Maybe Borrow) -- head = primary
    | Scratch !ScratchName !ScratchVis
    | Sticky !OutputId
    | Unplaced
data Slot
    = Single !WindowId
    | Group !GroupId !GroupLayout !(Stack WindowId) -- reserved, not MVP

-- end snippet
