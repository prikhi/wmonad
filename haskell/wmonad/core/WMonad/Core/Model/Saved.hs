{-# LANGUAGE OverloadedStrings #-}

{- | The WM's saved state: what the model holds that the compositor's
window snapshot does not, which the compositor keeps across mod+q and
hands to the next WM (@docs\/architecture.md@, section 4.4).

The state holds each window's tags, its place in each tag's order and its
focus there, where it floats if it floats, the tags that exist, each output's focus, the tags it shows
and the one of them it points at, what the layout commands set on each
tag, when each tag was last viewed, and the names of the config's layouts. It does not hold what the
snapshot brings again: each window's props and each output's rectangle.

The state is CBOR, and its first value is its version, so a later WM can
tell a state it cannot read. Encoding the same model gives the same
bytes, so a WM can send its state only when it changed. This WM saves
version 3 and reads versions 1 to 3. Version 1 has no pointed tag, so
each output points at the first of the tags it shows, the one with the
lowest rank. Versions 1 and 2 hold no floating window, so every window
of theirs is tiled: version 3 adds where each floating window floats
and when it was last raised, a waiting window's included.
-}
module WMonad.Core.Model.Saved (
    -- * The state
    Saved,
    SavedError (..),
    savedVersion,

    -- * Saving and reading it
    saveModel,
    readSaved,

    -- * Restoring it
    restoreSaved,
) where

import Codec.CBOR.Decoding (Decoder, decodeInt, decodeInteger, decodeListLen, decodeListLenOf, decodeString, decodeWord, decodeWord64)
import Codec.CBOR.Encoding (Encoding, encodeInteger, encodeListLen, encodeString, encodeWord, encodeWord64)
import Codec.CBOR.Read (deserialiseFromBytes)
import Codec.CBOR.Write (toStrictByteString)
import Control.Monad (foldM, replicateM, when)
import Data.ByteString (ByteString)
import Data.ByteString.Lazy qualified as Lazy
import Data.Foldable (minimumBy, toList)
import Data.Kind (Type)
import Data.List (elemIndex)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe, isJust, listToMaybe)
import Data.Ord (comparing)
import Data.Ratio (denominator, numerator)
import Data.Set (Set)
import Data.Set qualified as Set
import Data.Text (Text)
import Data.Text qualified as Text
import Numeric.Natural (Natural)
import WMonad.Core.IndexedMap qualified as IndexedMap
import WMonad.Core.Layout (Fractions (Fractions, fractionAcross, fractionDown), LayoutName, MasterRatio, countValue, layoutNameText, masterCount, masterRatio, mkLayoutName, ratioValue)
import WMonad.Core.Log (Field (Field), Level (Debug), LogW, Value (TextValue), logWith, target)
import WMonad.Core.Model.Base (Model (modelLayouts, modelTags, modelViewedAt), deleteWindow, modelOutputs, modelWindows, putOutput, putWindow, windowsOn)
import WMonad.Core.Model.Choice (Arrival, Landing)
import WMonad.Core.Model.Outputs (ViewOrder)
import WMonad.Core.Model.Spot (Spot (Spot, spotFocusedAt, spotRank))
import WMonad.Core.Model.Stored (
    FloatPlace (FloatPlace, floatRaisedAt, floatRect),
    Home (Home, homeFloat, homeOutput, homeSpots),
    Output (outputFocusedAt, outputViews),
    OwnRatio (OwnRatio, ownHeld, ownRatio),
    Placement (Placed, Waiting),
    TagLayout (TagLayout, tagLayoutMasters, tagLayoutPlace, tagLayoutRatio),
    Window (Window, windowPlacement, windowProps),
    unchangedLayout,
 )
import WMonad.Core.Model.Tag (OutputId, TagId (TagId, tagName, tagOutput), TagName, mkOutputId, mkTagName, outputIdText, tagNameText)
import WMonad.Core.Model.Window (WindowId, WindowProps, windowIdFromWire, windowIdToWire)
import WMonad.Core.Model.Windows (LandedAfter (OutputGone, Waited), floatLanded, logLanding, openWindow, openWindowAs, propsOf, windowIds)
import WMonad.Core.NonEmptyMap (NonEmptyMap)
import WMonad.Core.NonEmptyMap qualified as NonEmptyMap
import WMonad.Core.PointedMap (PointedMap)
import WMonad.Core.PointedMap qualified as PointedMap
import WMonad.Core.Stacking (FloatRect (FloatRect, floatCenter, floatHeight, floatWidth))

-- | A state a WM saved, read back.
type Saved :: Type
data Saved = Saved
    { savedWindows :: !(Map WindowId Placement)
    -- ^ Where each window was.
    , savedTags :: !(Set TagId)
    -- ^ The tags that existed, such as those an output got on connecting.
    , savedOutputs :: !(Map OutputId SavedOutput)
    -- ^ Each output's focus and views.
    , savedLayouts :: !(Map TagId TagLayout)
    -- ^ What the layout commands set on each tag.
    , savedViewedAt :: !(Map TagId Integer)
    -- ^ When each tag was last viewed.
    , savedLayoutNames :: ![NonEmpty LayoutName]
    -- ^ The names of each layout in the config's list, in its order.
    }
    deriving stock (Eq, Show)

-- | What a state holds for one output.
type SavedOutput :: Type
data SavedOutput = SavedOutput
    { savedFocusedAt :: !Integer
    -- ^ When the output last got the focus.
    , savedViews :: !(PointedMap TagName Integer)
    -- ^ The tags it showed, each with its rank, and the one it pointed at.
    }
    deriving stock (Eq, Show)

-- | Why a state cannot be read.
type SavedError :: Type
data SavedError
    = -- | A version this WM does not read.
      UnknownVersion !Word
    | -- | Bytes that are not a state of a version it reads, with what was wrong.
      Unreadable !Text
    deriving stock (Eq, Show)

-- | The version of the state this WM saves.
savedVersion :: Word
savedVersion = 3

{- | The model's state, for the config whose layouts have these names in
their list's order.
-}
saveModel :: [NonEmpty LayoutName] -> Model -> ByteString
saveModel names model =
    toStrictByteString $
        encodeListLen 7
            <> encodeWord savedVersion
            <> list window (Map.toList (IndexedMap.toMap (modelWindows model)))
            <> list tag (Set.toList (modelTags model))
            <> list output (Map.toList (modelOutputs model))
            <> list layout (Map.toList (modelLayouts model))
            <> list viewed (Map.toList (modelViewedAt model))
            <> list (list (encodeString . layoutNameText) . toList) names
  where
    window (w, known) = encodeListLen 2 <> encodeWord64 (windowIdToWire w) <> placement (windowPlacement known)
    placement = \case
        Waiting n floated -> encodeListLen 3 <> encodeWord 0 <> encodeInteger n <> optional floatPlace floated
        Placed home -> encodeListLen 4 <> encodeWord 1 <> encodeString (outputIdText (homeOutput home)) <> list spot (toList (NonEmptyMap.toList (homeSpots home))) <> optional floatPlace (homeFloat home)
    floatPlace FloatPlace{floatRect = FloatRect{floatCenter = Fractions{fractionAcross, fractionDown}, floatWidth, floatHeight}, floatRaisedAt} =
        encodeListLen 5 <> rational fractionAcross <> rational fractionDown <> foldMap (encodeInteger . toInteger) [floatWidth, floatHeight] <> encodeInteger floatRaisedAt
    spot (name, Spot{spotRank, spotFocusedAt}) = encodeListLen 3 <> encodeString (tagNameText name) <> encodeInteger spotRank <> encodeInteger spotFocusedAt
    tag t = encodeListLen 2 <> encodeString (outputIdText (tagOutput t)) <> encodeString (tagNameText (tagName t))
    output (o, known) =
        encodeListLen 4
            <> encodeString (outputIdText o)
            <> encodeInteger (outputFocusedAt known)
            <> list view (toList (PointedMap.toList (outputViews known)))
            <> encodeString (tagNameText (fst (PointedMap.pointed (outputViews known))))
    view (name, rank) = encodeListLen 2 <> encodeString (tagNameText name) <> encodeInteger rank
    layout (t, TagLayout{tagLayoutPlace, tagLayoutRatio, tagLayoutMasters}) =
        encodeListLen 4 <> tag t <> encodeInteger (toInteger tagLayoutPlace) <> optional ownRatio' tagLayoutRatio <> optional (encodeInteger . toInteger . countValue) tagLayoutMasters
    ownRatio' OwnRatio{ownRatio, ownHeld} = encodeListLen 2 <> ratio ownRatio <> optional ratio ownHeld
    ratio = rational . ratioValue
    rational value = encodeListLen 2 <> encodeInteger (numerator value) <> encodeInteger (denominator value)
    viewed (t, n) = encodeListLen 2 <> tag t <> encodeInteger n

-- | A list of values, as a CBOR array.
list :: (a -> Encoding) -> [a] -> Encoding
list encode values = encodeListLen (fromIntegral (length values)) <> foldMap encode values

-- | An absent or present value, as an array of none or one.
optional :: (a -> Encoding) -> Maybe a -> Encoding
optional encode = maybe (encodeListLen 0) (\value -> encodeListLen 1 <> encode value)

-- | Read a state a WM saved.
readSaved :: ByteString -> Either SavedError Saved
readSaved bytes = case deserialiseFromBytes decodeSaved (Lazy.fromStrict bytes) of
    Left err -> Left (Unreadable (Text.pack (show err)))
    -- A state of another version is not read past its version.
    Right (_, Left (UnknownVersion version)) -> Left (UnknownVersion version)
    Right (rest, read')
        | not (Lazy.null rest) -> Left (Unreadable "bytes after the state")
        | otherwise -> read'

-- | The decoder of a state: its version first, then a state of that version.
decodeSaved :: forall s. Decoder s (Either SavedError Saved)
decodeSaved = do
    size <- decodeListLen
    version <- decodeWord
    if version `notElem` [1 .. savedVersion]
        then pure (Left (UnknownVersion version))
        else do
            when (size /= 7) (fail "a state of versions 1 to 3 holds 7 values")
            windows <- many' (window version)
            tags <- many' tag
            outputs <- many' (output version)
            layouts <- many' layout
            viewed <- many' viewedAt
            names <- many' (many' (decodeString >>= named mkLayoutName) >>= nonEmpty "a layout's names")
            pure . Right $
                Saved
                    { savedWindows = Map.fromList windows
                    , savedTags = Set.fromList tags
                    , savedOutputs = Map.fromList outputs
                    , savedLayouts = Map.fromList layouts
                    , savedViewedAt = Map.fromList viewed
                    , savedLayoutNames = names
                    }
  where
    window :: Word -> Decoder s (WindowId, Placement)
    window version = do
        decodeListLenOf 2
        w <- windowIdFromWire <$> decodeWord64
        (w,) <$> placement version
    {- Versions 1 and 2 hold no floating window: a waiting window there has
    2 values and a placed one 3, and in version 3 each has one more. -}
    placement :: Word -> Decoder s Placement
    placement version = do
        size <- decodeListLen
        kind <- decodeWord
        case (size, kind) of
            (2, 0) | version < 3 -> (`Waiting` Nothing) <$> decodeInteger
            (3, 0) | version >= 3 -> Waiting <$> decodeInteger <*> option floatPlace
            (3, 1) | version < 3 -> placed (pure Nothing)
            (4, 1) | version >= 3 -> placed (option floatPlace)
            _ -> fail "a placement is waiting or placed"
    placed :: Decoder s (Maybe FloatPlace) -> Decoder s Placement
    placed floating = do
        home <- outputId
        spots <- many' spot >>= nonEmpty "a window's spots"
        floated <- floating
        pure (Placed Home{homeOutput = home, homeSpots = fromPairs spots, homeFloat = floated})
    floatPlace :: Decoder s FloatPlace
    floatPlace = do
        decodeListLenOf 5
        across <- part
        down <- part
        width <- decodeInt
        height <- decodeInt
        when (width < 0 || height < 0) (fail "a floating window's size is 0 or more")
        raisedAt <- decodeInteger
        pure FloatPlace{floatRect = FloatRect{floatCenter = Fractions{fractionAcross = across, fractionDown = down}, floatWidth = width, floatHeight = height}, floatRaisedAt = raisedAt}
    -- A part of an output's width or height, from 0 to 1.
    part :: Decoder s Rational
    part = rational >>= \r -> if r < 0 || r > 1 then fail "a part of an output is from 0 to 1" else pure r
    spot :: Decoder s (TagName, Spot)
    spot = do
        decodeListLenOf 3
        name <- tagName'
        rank <- decodeInteger
        focusedAt <- decodeInteger
        pure (name, Spot{spotRank = rank, spotFocusedAt = focusedAt})
    tag :: Decoder s TagId
    tag = do
        decodeListLenOf 2
        TagId <$> outputId <*> tagName'
    -- Version 1 holds no pointed tag: the output points at its first shown tag.
    output :: Word -> Decoder s (OutputId, SavedOutput)
    output version = do
        decodeListLenOf (if version == 1 then 3 else 4)
        o <- outputId
        focusedAt <- decodeInteger
        views <- many' view >>= nonEmpty "an output's views"
        at <- if version == 1 then pure (fst (minimumBy (comparing (\(name, rank) -> (rank, name))) views)) else tagName'
        pointedViews <- maybe (fail "an output points at a tag it shows") pure (pointedPairs at views)
        pure (o, SavedOutput{savedFocusedAt = focusedAt, savedViews = pointedViews})
    view :: Decoder s (TagName, Integer)
    view = do
        decodeListLenOf 2
        (,) <$> tagName' <*> decodeInteger
    layout :: Decoder s (TagId, TagLayout)
    layout = do
        decodeListLenOf 4
        t <- tag
        place <- decodeInteger
        place' <- if place < 0 then fail "a layout's place is 0 or more" else pure (fromInteger place :: Natural)
        own <- option ownRatio'
        masters <- option (decodeInteger >>= \n -> maybe (fail "a master count is 0 or more, and fits an Int") pure (if n > toInteger (maxBound :: Int) then Nothing else masterCount (fromInteger n)))
        pure (t, TagLayout{tagLayoutPlace = place', tagLayoutRatio = own, tagLayoutMasters = masters})
    ownRatio' :: Decoder s OwnRatio
    ownRatio' = do
        decodeListLenOf 2
        r <- ratio
        held <- option ratio
        pure OwnRatio{ownRatio = r, ownHeld = held}
    ratio :: Decoder s MasterRatio
    ratio = rational >>= maybe (fail "a master ratio is between 0 and 1") pure . masterRatio
    rational :: Decoder s Rational
    rational = do
        decodeListLenOf 2
        n <- decodeInteger
        d <- decodeInteger
        when (d <= 0) (fail "a ratio's denominator is above 0")
        pure (fromInteger n / fromInteger d)
    viewedAt :: Decoder s (TagId, Integer)
    viewedAt = do
        decodeListLenOf 2
        (,) <$> tag <*> decodeInteger
    outputId :: Decoder s OutputId
    outputId = decodeString >>= named mkOutputId
    tagName' :: Decoder s TagName
    tagName' = decodeString >>= named mkTagName

-- | A value under a smart constructor, or a failed read.
named :: (Show e) => (Text -> Either e a) -> Text -> Decoder s a
named make text = either (\err -> fail ("a name that is not one: " <> show err)) pure (make text)

-- | A CBOR array of values.
many' :: Decoder s a -> Decoder s [a]
many' decode = decodeListLen >>= (`replicateM` decode)

-- | An array of none or one.
option :: Decoder s a -> Decoder s (Maybe a)
option decode = do
    size <- decodeListLen
    case size of
        0 -> pure Nothing
        1 -> Just <$> decode
        _ -> fail "an optional value holds none or one"

-- | A list that is not empty, or a failed read naming `what`.
nonEmpty :: String -> [a] -> Decoder s (NonEmpty a)
nonEmpty what = \case
    first : rest -> pure (first :| rest)
    [] -> fail (what <> " are never empty")

-- | A map of the pairs that points at a key, the last of two with one key winning. Nothing if no pair has the key.
pointedPairs :: (Ord k) => k -> NonEmpty (k, v) -> Maybe (PointedMap k v)
pointedPairs at ((key, value) :| rest) = PointedMap.point at (foldl (\built (k, v) -> PointedMap.insert k v built) (PointedMap.singleton key value) rest)

-- | A map of the pairs, the last of two with one key winning.
fromPairs :: (Ord k) => NonEmpty (k, v) -> NonEmptyMap k v
fromPairs ((key, value) :| rest) = foldl (\built (k, v) -> NonEmptyMap.insert k v built) (NonEmptyMap.singleton key value) rest

{- | Restore a saved state onto the model that the next WM built from the
compositor's snapshot. A connected output gets back its focus, the tags
it showed and the one it pointed at. A window on a connected output gets back its tags, its
place in each tag's order and its focus there. Any other window, such as
one that opened while no WM ran, lands again as a new one would, as the
'Arrival', the 'Landing' and the 'ViewOrder' say. A tag gets back what the layout
commands set on it, its layout moved by name to its place in this
config's list (ADR 0042): it keeps its place where the name there is the
same, takes the first place of that name otherwise, and the first layout
when the list no longer has the name.

A window that floated on an output that is no longer connected floats on
the output it lands on, as 'WMonad.Core.Model.Windows.floatLanded'
places it, with its record. With no output connected, it waits with
where it floats, and 'WMonad.Core.Model.Windows.placeWaiting' makes it
float where it lands later.

Each connected output the state holds makes one debug record under
@wm.core@ with the output and the tag it points at. Each window the
state places makes one debug record under @wm.core@ with the window,
the output and its tags. Each window the state holds that lands again
makes one debug record under @wm.core@, as a new window's landing
does, with the message @a window lands again after the restart@. Each
such window that waits again makes one debug record under @wm.core@
with the window, with the message @a window waits again after the
restart@. A window the state does not hold makes the record of a new
window instead. Such a window that opened while no WM ran lands with
@a new window lands on an output@ and waits with @a new window waits
for an output@.
-}
restoreSaved :: Arrival -> Landing -> ViewOrder -> [NonEmpty LayoutName] -> Saved -> Model -> LogW Model
restoreSaved arrival landing order names saved model = do
    outputs <- restoreOutputs
    placed <- restorePlaced outputs
    landed <- foldM reland placed others
    pure (withLayouts landed)
  where
    connected o = Map.member o (modelOutputs model)
    {- The outputs, the tags and when each tag was last viewed. An output or
    a tag the state does not hold, such as one that connected while no WM
    ran, takes a number below the state's, so the state's focus and its
    order of views win. -}
    restoreOutputs = foldM restoreOutput (foldl lowerOutput model{modelTags = modelTags model <> Set.filter (connected . tagOutput) (savedTags saved), modelViewedAt = views} (Map.toList unsavedOutputs)) (Map.toList (savedOutputs saved))
    restoreOutput :: Model -> (OutputId, SavedOutput) -> LogW Model
    restoreOutput built (o, kept) = case Map.lookup o (modelOutputs built) of
        Just known -> do
            logWith Debug (target "wm.core") [Field "output" (TextValue (outputIdText o)), Field "tag" (TextValue (tagNameText (fst (PointedMap.pointed (savedViews kept)))))] "an output shows its tag from before the restart"
            pure (putOutput o known{outputFocusedAt = savedFocusedAt kept, outputViews = savedViews kept} built)
        Nothing -> pure built
    unsavedOutputs = Map.difference (modelOutputs model) (savedOutputs saved)
    focusShift = below (map savedFocusedAt (Map.elems (savedOutputs saved))) (map outputFocusedAt (Map.elems unsavedOutputs))
    lowerOutput built (o, known) = putOutput o known{outputFocusedAt = outputFocusedAt known - focusShift} built
    savedViewed = Map.filterWithKey (\t _ -> connected (tagOutput t)) (savedViewedAt saved)
    unsavedViewed = Map.difference (modelViewedAt model) savedViewed
    views = Map.union savedViewed (fmap (subtract (below (Map.elems savedViewed) (Map.elems unsavedViewed))) unsavedViewed)
    -- How far to move the @lower@ numbers, in their order, so that each is below every one of @kept@.
    below :: [Integer] -> [Integer] -> Integer
    below kept lower = case (NonEmpty.nonEmpty kept, NonEmpty.nonEmpty lower) of
        (Just k, Just l) -> max 0 (maximum l - minimum k + 1)
        _ -> 0
    -- The windows the state places on a connected output, which the snapshot holds,
    -- with each one's home and props from the snapshot.
    restored :: Map WindowId (Home, WindowProps)
    restored = Map.fromList [(w, (home, props)) | (w, Placed home) <- Map.toList (savedWindows saved), connected (homeOutput home), Just props <- [propsOf w model]]
    -- The others, which land again after the restored ones.
    others = [(w, props) | w <- windowIds model, Map.notMember w restored, Just props <- [propsOf w model]]
    restorePlaced :: Model -> LogW Model
    restorePlaced outputs = foldM restoreWindow (foldl (flip deleteWindow) outputs (map fst others)) (Map.toList restored)
    restoreWindow :: Model -> (WindowId, (Home, WindowProps)) -> LogW Model
    restoreWindow built (w, (home, props)) = do
        logLanding w (fmap (TagId (homeOutput home) . fst) (NonEmptyMap.toList (homeSpots home))) "a window returns to its place from before the restart"
        pure (putWindow w Window{windowProps = props, windowPlacement = Placed home} built)
    reland built (w, props) = do
        -- Only a window the saved state holds lands or waits again. A
        -- window that opened while no WM ran is new, so it logs as one.
        opened <-
            if Map.member w (savedWindows saved)
                then openWindowAs "a window lands again after the restart" "a window waits again after the restart" arrival landing order w props built
                else openWindow arrival landing order w props built
        floatAgain
            w
            ( case opened of
                Right landed -> landed
                Left _ -> built
            )
    {- A window that floated, on an output that is gone or while it waited,
    floats again where it landed, or waits on with its float. -}
    floatAgain w built = case (Map.lookup w (savedWindows saved), IndexedMap.lookup w (modelWindows built)) of
        (Just savedAs, Just known)
            | Just place <- savedFloat savedAs -> case windowPlacement known of
                Waiting n _ -> pure (putWindow w known{windowPlacement = Waiting n (Just place)} built)
                Placed _ -> floatLanded (landedAfter savedAs) w place built
        _ -> pure built
    landedAfter = \case
        Placed _ -> OutputGone
        Waiting _ _ -> Waited
    savedFloat = \case
        Placed Home{homeFloat} -> homeFloat
        Waiting _ floated -> floated
    withLayouts built =
        built
            { modelLayouts =
                Map.union
                    (Map.fromList [(t, moved) | (t, kept) <- Map.toList (savedLayouts saved), isJust (windowsOn t built), let moved = movedPlace kept, moved /= unchangedLayout])
                    (modelLayouts built)
            }
    movedPlace kept = kept{tagLayoutPlace = fromMaybe 0 (placeOf (tagLayoutPlace kept))}
    placeOf place = do
        old <- at place (savedLayoutNames saved)
        if at place names == Just old then Just place else fromIntegral <$> elemIndex old names
    at :: Natural -> [a] -> Maybe a
    at place = listToMaybe . drop (fromIntegral place)
