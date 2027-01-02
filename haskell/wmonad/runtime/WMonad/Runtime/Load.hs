{-# LANGUAGE OverloadedStrings #-}

{- | The config's load (@docs\/architecture.md@, section 5.5): before the
WM serves its session, or when it only checks its config with
@--check@, it forces the config's values and checks its keymap.

Each value is forced on its own, under the config's step budget, so a
value that throws or never ends is one error, and the load goes on to
the next: the config itself, its tags, its layouts and their names, and
each binding's key, description and group. A plain string that is no key
throws its parser's error when it is forced, which the load reports with
the binding's place. Then the keymap's check runs on the bindings whose
fields all forced. A config with any error fails to load, with the
diagnostic of each error: first those of the values, in the config's
order, then those of the keymap's check, in the order of the bindings.
-}
module WMonad.Runtime.Load (
    Loaded (..),
    loadConfig,
) where

import Control.Exception (SomeException, displayException, fromException)
import Data.Either (fromRight, partitionEithers)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty, nonEmpty, prependList)
import Data.Text (Text)
import Data.Text qualified as Text
import Effectful (Eff, (:>))
import WMonad.Core (Config (configKeys, configLayouts, configStepBudget, configTags))
import WMonad.Core.Budget (StepBudget, defaultStepBudget)
import WMonad.Core.ConfigCode (codePlace, forcedEach)
import WMonad.Core.Key (KeyNotParsed (KeyNotParsed))
import WMonad.Core.Keymap (Binding (bindingAction, bindingDescription, bindingGroup, bindingKey), Keymap, KeymapError (BoundTwice, Reserved), keymap)
import WMonad.Core.Layout (layoutNames)
import WMonad.Core.Log (Location)
import WMonad.Runtime.Diagnostic (Diagnostic, ValueFailure (ValueRanPast, ValueThrew), configValueFailed, errorThrew, keyBoundTwice, keyNotAKey, keyReserved)
import WMonad.Runtime.Log (forced, forcedOrStopped)
import WMonad.Runtime.StepTimer (Budgeted (Ended, PastBudget), StepTimer, withinBudget)

-- | A config that loaded, with its checked keymap.
type Loaded :: Type
data Loaded = Loaded
    { loadedConfig :: Config
    -- ^ The config, its values forced.
    , loadedKeymap :: Keymap
    -- ^ Its bindings, checked.
    }

-- | How forcing a value failed.
type Failed :: Type
data Failed
    = -- | It threw this exception.
      Threw SomeException
    | -- | It ran past this step budget.
      RanPast StepBudget

{- | The config, its values forced and its keymap checked, or the
diagnostic of each error. The config itself is forced under the default
step budget, since its own budget is one of its values, and every other
value under the config's.
-}
loadConfig :: (StepTimer :> es) => Config -> Eff es (Either (NonEmpty Diagnostic) Loaded)
loadConfig config =
    forcing defaultStepBudget config >>= \case
        Right loaded -> loadValues loaded
        Left failed -> Left . pure <$> valueFailed "the config" Nothing failed

-- | The values of a config that forced, then its keymap's check.
loadValues :: (StepTimer :> es) => Config -> Eff es (Either (NonEmpty Diagnostic) Loaded)
loadValues config = do
    tags <- valueErrors budget "the config's tags" Nothing (forcedEach (configTags config))
    layouts <- valueErrors budget "the config's layouts" Nothing (forcedEach (fmap (forcedEach . layoutNames) (configLayouts config)))
    (bindingErrors, bindings) <-
        forcing budget (length (configKeys config)) >>= \case
            Right _ -> partitionEithers <$> traverse (loadBinding budget) (configKeys config)
            Left failed -> (\diagnostic -> ([[diagnostic]], [])) <$> valueFailed "the config's keys" Nothing failed
    let valueDiagnostics = tags <> layouts <> concat bindingErrors
    pure $ case (keymap bindings, nonEmpty valueDiagnostics) of
        (Right checked, Nothing) -> Right Loaded{loadedConfig = config, loadedKeymap = checked}
        (Right _, Just errors) -> Left errors
        (Left keymapErrors, _) -> Left (prependList valueDiagnostics (fmap keymapDiagnostic keymapErrors))
  where
    budget = configStepBudget config

{- | A binding with each of its fields forced, or the diagnostic of each
field that failed, at the binding's place.
-}
loadBinding :: (StepTimer :> es) => StepBudget -> Binding -> Eff es (Either [Diagnostic] Binding)
loadBinding budget binding =
    forcing budget (bindingAction binding) >>= \case
        Left failed -> Left . pure <$> valueFailed "a binding of the config's keys" Nothing failed
        Right code -> do
            let place = codePlace code
                named field = field <> " of " <> maybe "a binding" (const "the binding") place
            description <- forcing budget (bindingDescription binding)
            descriptionErrors <- either (fmap pure . valueFailed (named "the description") place) (const (pure [])) description
            groupErrors <- valueErrors budget (named "the group") place (bindingGroup binding)
            keyErrors <-
                forcing budget (bindingKey binding) >>= \case
                    Right _ -> pure []
                    Left (Threw err) | Just (KeyNotParsed why) <- fromException err -> pure [keyNotAKey (fromRight "" description) place why]
                    Left failed -> pure <$> valueFailed (named "the key") place failed
            pure $ case descriptionErrors <> groupErrors <> keyErrors of
                [] -> Right binding
                errors -> Left errors

-- | The diagnostic of the value, as @what@ names it, at the place, when it fails to force.
valueErrors :: (StepTimer :> es) => StepBudget -> Text -> Maybe Location -> a -> Eff es [Diagnostic]
valueErrors budget what place value = either (fmap pure . valueFailed what place) (const (pure [])) =<< forcing budget value

-- | The diagnostic of an error of the keymap's check.
keymapDiagnostic :: KeymapError -> Diagnostic
keymapDiagnostic = \case
    BoundTwice twice -> keyBoundTwice twice
    Reserved reserved -> keyReserved reserved

-- | The value forced to weak head normal form under the budget, or how that failed.
forcing :: (StepTimer :> es) => StepBudget -> a -> Eff es (Either Failed a)
forcing budget value =
    withinBudget budget (forcedOrStopped value) >>= \case
        Ended result -> pure (either (Left . Threw) Right result)
        PastBudget _ -> pure (Left (RanPast budget))

{- | The diagnostic of a value, as @what@ names it, that failed at the
place. The text of what it threw is forced under a budget and a guard of
its own: a text that throws or never ends shows as 'errorThrew'.
-}
valueFailed :: (StepTimer :> es) => Text -> Maybe Location -> Failed -> Eff es Diagnostic
valueFailed what place = \case
    Threw err -> do
        shown <- withinBudget defaultStepBudget (forced (Text.pack (displayException err)))
        pure . configValueFailed what place . ValueThrew $ case shown of
            Ended text -> fromRight errorThrew text
            PastBudget _ -> errorThrew
    RanPast budget -> pure (configValueFailed what place (ValueRanPast budget))
