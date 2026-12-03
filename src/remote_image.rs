use crate::image_processing::{prepare_image, PreparedImage};
use reqwest::{
    header::{ACCEPT, CONTENT_TYPE},
    Client, Url,
};
use std::{error::Error, time::Duration};

#[derive(Clone)]
pub struct ImageDownloader {
    client: Client,
    hosts: Vec<String>,
    max_redirects: usize,
    max_bytes: usize,
    max_dimension: u32,
    timeout: Duration,
}

impl ImageDownloader {
    pub fn new(
        hosts: &str,
        max_redirects: usize,
        max_bytes: usize,
        max_dimension: u32,
        timeout: Duration,
    ) -> Result<Self, reqwest::Error> {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("SEEFIX-Agent/2.0")
            .build()?;
        Ok(Self {
            client,
            max_redirects,
            max_bytes,
            max_dimension,
            timeout,
            hosts: hosts
                .split(',')
                .map(|host| host.trim().trim_matches('.').to_ascii_lowercase())
                .filter(|host| !host.is_empty())
                .collect(),
        })
    }

    pub fn limited_to(&self, dimension: u32) -> Self {
        Self {
            max_dimension: self.max_dimension.min(dimension.max(1)),
            ..self.clone()
        }
    }

    fn validate(&self, url: &Url) -> Result<(), &'static str> {
        if url.scheme() != "https" {
            return Err("Report image URL must use HTTPS.");
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err("Report image URL must not contain credentials.");
        }
        let host = url
            .host_str()
            .ok_or("Report image URL has no hostname.")?
            .trim_matches('.');
        if !self.hosts.iter().any(|allowed| {
            host == allowed
                || host
                    .strip_suffix(allowed)
                    .is_some_and(|prefix| prefix.ends_with('.'))
        }) {
            return Err("Report image host is not allowed.");
        }
        Ok(())
    }

    pub async fn prepare(
        &self,
        raw_url: &str,
    ) -> Result<PreparedImage, Box<dyn Error + Send + Sync>> {
        let started = std::time::Instant::now();
        let bytes = tokio::time::timeout(self.timeout, self.download(raw_url)).await??;
        let download_ms = started.elapsed().as_millis();
        let max_bytes = self.max_bytes;
        let max_dimension = self.max_dimension;
        let image =
            tokio::task::spawn_blocking(move || prepare_image(&bytes, max_bytes, max_dimension))
                .await??;
        eprintln!(
            "SEEFIX image download_ms={download_ms} total_preparation_ms={}",
            started.elapsed().as_millis()
        );
        Ok(image)
    }

    pub async fn prepare_many(
        &self,
        urls: &[&str],
    ) -> Result<Vec<PreparedImage>, Box<dyn Error + Send + Sync>> {
        let mut prepared = Vec::with_capacity(urls.len());
        for pair in urls.chunks(2) {
            let second = async {
                match pair.get(1) {
                    Some(url) => self.prepare(url).await.map(Some),
                    None => Ok(None),
                }
            };
            let (first, second) = tokio::try_join!(self.prepare(pair[0]), second)?;
            prepared.push(first);
            prepared.extend(second);
        }
        Ok(prepared)
    }

    async fn download(&self, raw_url: &str) -> Result<Vec<u8>, Box<dyn Error + Send + Sync>> {
        let mut url = Url::parse(raw_url.trim()).map_err(|_| "Report image URL is invalid.")?;
        for redirects in 0..=self.max_redirects {
            self.validate(&url)?;
            let mut response = self
                .client
                .get(url.clone())
                .header(ACCEPT, "image/jpeg,image/png,image/webp")
                .send()
                .await
                .map_err(|_| "Unable to download the report image.")?;
            if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                if redirects == self.max_redirects {
                    return Err("Remote image exceeded the redirect limit.".into());
                }
                let target = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or("Remote image redirect has no location.")?;
                url = url
                    .join(target)
                    .map_err(|_| "Remote image redirect is invalid.")?;
                continue;
            }
            if !response.status().is_success() {
                return Err("Unable to download the report image.".into());
            }
            let mime = response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("")
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if !matches!(mime.as_str(), "image/jpeg" | "image/png" | "image/webp") {
                return Err("Remote report URL returned unsupported MIME type.".into());
            }
            if response
                .content_length()
                .is_some_and(|size| size > self.max_bytes as u64)
            {
                return Err("Remote image exceeds the configured maximum size.".into());
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| "Unable to download the report image.")?
            {
                if chunk.len() > self.max_bytes - bytes.len() {
                    return Err(
                        "Downloaded report image exceeds the configured maximum size.".into(),
                    );
                }
                bytes.extend_from_slice(&chunk);
            }
            return Ok(bytes);
        }
        Err("Remote image exceeded the redirect limit.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_image_limit_does_not_change_shared_downloader() {
        let downloader =
            ImageDownloader::new("res.cloudinary.com", 3, 1024, 512, Duration::from_secs(1))
                .unwrap();
        assert_eq!(downloader.limited_to(384).max_dimension, 384);
        assert_eq!(downloader.limited_to(1024).max_dimension, 512);
        assert_eq!(downloader.max_dimension, 512);
    }

    #[test]
    fn enforces_https_credentials_and_host_boundaries() {
        let downloader =
            ImageDownloader::new("res.cloudinary.com", 3, 1024, 512, Duration::from_secs(1))
                .unwrap();
        for (url, expected) in [
            ("https://res.cloudinary.com/image.jpg", true),
            ("https://cdn.res.cloudinary.com/image.jpg", true),
            ("http://res.cloudinary.com/image.jpg", false),
            ("https://user@res.cloudinary.com/image.jpg", false),
            ("https://res.cloudinary.com.example.test/image.jpg", false),
            ("https://fake-res.cloudinary.com/image.jpg", false),
        ] {
            assert_eq!(
                downloader.validate(&Url::parse(url).unwrap()).is_ok(),
                expected
            );
        }
    }
}
