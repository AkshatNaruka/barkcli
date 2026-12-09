class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.85"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.85/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "809b60b804e2d0b6fbc22e9639eefc355f0c345862b86aa44692ea84939fada7"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.85/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "15e3838df206327646d41c5f305c92f9cb19aa5199118d8128be6dcb760fb9f5"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.85/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "a0b74cf3a3a7e0b15066b217ad03312826b28143075d0ac327c83fc800f049f4"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.85/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "75f3d91788b317d120d5274c19726ca104420fbc5f7591f890a7e867454cf934"
    end
  end

  def install
    bin.install "barkcli"
  end

  test do
    system "#{bin}/barkcli", "--version"
  end

  livecheck do
    url :stable
    regex(/^v?(d+(?:.d+)+)$/i)
  end
end
