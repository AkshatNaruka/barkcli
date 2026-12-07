class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.79"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.79/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "3d207004074f8cedb294c0ea613fca13f8504ee6a2336a205e8255d20ad8384a"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.79/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "7c0f014c7d0d0fce6a02c8a5cf40c1d33e5e1308341b0ac50b091b42d42ae839"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.79/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "36605c857f56b1181e988a884036a400c96cb058b2bd8ae96d57ebb97a3f6ff7"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.79/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "83d52e6678cec1aa2deaa154776f0b4e0baf01377f169d0b2ed877b3189e0654"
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
