---
groups: Start: basics dev-loop first-app | Build: screens adapt assets animation scenes testing ai-agent | Ship: shipping | Coming from: coming-from-html coming-from-react coming-from-react-native coming-from-electron | Advanced: performance custom-runtime
---
# Guides

Code examples and step-by-step procedures for usual tasks with SolidRT.

## Start

- [Basics](/guides/basics/) - make an app, run it, change it, and pack it
  into one executable file. Start here.
- [Dev loop](/guides/dev-loop/) - edit, save, see the result. What causes a
  reload, how to run the app on your phone, and what to do when the window
  does not respond.
- [Build a small app](/guides/first-app/) - a reading list with a search, a
  database and a setting. The guides on screens and on tests continue with
  this app.

## Build

- [Screens and navigation](/guides/screens/) - more than one screen, the
  Back button, links and tabs.
- [Adapt to each screen](/guides/adapt/) - one app for a phone, a computer
  and a TV: window sizes, light and dark, finger, mouse and remote control.
- [Assets](/guides/assets/) - put files in `assets/`. What the dev server
  and the build convert, and how to write a rule for a file.
- [Animation](/guides/animation/) - animate with the `transition` prop and
  with `onFrame`: prop changes, enter and exit, layout changes, and what is
  fast to animate.
- [A first 2D or 3D scene](/guides/scenes/) - a camera, lights, things that
  respond to a tap, and a layer of sprites.
- [Test your app](/guides/testing/) - tests that use the app as a person
  does, without a window.
- [Build with an AI agent](/guides/ai-agent/) - let an agent see and use
  the running app.

## Ship

- [Pack and share your app](/guides/shipping/) - the name, the icon, a file
  for a computer, an APK for Android, and updates.

## Coming from

- [Coming from HTML](/guides/coming-from-html/) - an overview of the
  elements, compared to HTML, and the usual errors.
- [Coming from React](/guides/coming-from-react/) - a short comparison of
  the reactive model, for React developers.
- [Coming from Expo/React Native](/guides/coming-from-react-native/) - the
  elements, device APIs and workflow, compared to SolidRT. What SolidRT has
  that React Native does not have, and what SolidRT does not have.
- [Coming from Electron](/guides/coming-from-electron/) - one process, no
  browser, one executable file. What does not work the same, and what
  SolidRT does not have.

## Advanced

- [Performance](/guides/performance/) - JavaScript as the scripting
  language of a Rust engine. Where each type of work belongs: the runtime,
  detached elements, the GPU, the spatial core, isolates, WebAssembly and
  Rust.
- [Build a custom runtime](/guides/custom-runtime/) - make your own runtime
  with only the features that you want. Then add your own native code to it.
