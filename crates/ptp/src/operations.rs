//! Standard operations. Vendor extensions can use the same session via call.
use crate::*;

impl<T: Transport> Session<T> {
    pub async fn device_info(&mut self) -> Result<DeviceInfo> {
        DeviceInfo::parse(&self.call(GET_DEVICE_INFO, &[], None).await?.data)
    }
    pub async fn storage_ids(&mut self) -> Result<Vec<u32>> {
        Reader::new(&self.call(GET_STORAGE_IDS, &[], None).await?.data).u32_array()
    }
    pub async fn storage_info(&mut self, storage: u32) -> Result<StorageInfo> {
        StorageInfo::parse(&self.call(GET_STORAGE_INFO, &[storage], None).await?.data)
    }
    pub async fn handles(&mut self, storage: u32, format: u16, parent: u32) -> Result<Vec<u32>> {
        Reader::new(
            &self
                .call(GET_OBJECT_HANDLES, &[storage, format.into(), parent], None)
                .await?
                .data,
        )
        .u32_array()
    }
    pub async fn object_info(&mut self, handle: u32) -> Result<ObjectInfo> {
        ObjectInfo::parse(&self.call(GET_OBJECT_INFO, &[handle], None).await?.data)
    }
    pub async fn thumbnail(&mut self, handle: u32) -> Result<Vec<u8>> {
        Ok(self.call(GET_THUMB, &[handle], None).await?.data)
    }
    pub async fn object(&mut self, handle: u32) -> Result<Vec<u8>> {
        Ok(self.call(GET_OBJECT, &[handle], None).await?.data)
    }
    pub async fn partial(&mut self, handle: u32, offset: u32, length: u32) -> Result<Vec<u8>> {
        let reply = self
            .call(GET_PARTIAL_OBJECT, &[handle, offset, length], None)
            .await?;
        if reply.data.len() > length as usize
            || reply
                .params
                .first()
                .is_some_and(|&actual| actual as usize != reply.data.len())
        {
            return Err(Error::Protocol("partial object length mismatch".into()));
        }
        Ok(reply.data)
    }
    pub async fn upload(&mut self, info: &ObjectInfo, bytes: &[u8]) -> Result<u32> {
        if bytes.len() != info.size as usize {
            return Err(Error::Protocol("upload size mismatch".into()));
        }
        let reply = self
            .call(
                SEND_OBJECT_INFO,
                &[info.storage, info.parent],
                Some(&info.encode()?),
            )
            .await?;
        let handle = *reply
            .params
            .get(2)
            .ok_or_else(|| Error::Protocol("missing upload handle".into()))?;
        self.call(SEND_OBJECT, &[], Some(bytes)).await?;
        Ok(handle)
    }
    pub async fn delete_object(&mut self, handle: u32) -> Result<()> {
        if handle == u32::MAX || handle == 0 {
            return Err(Error::Protocol("expected a single object handle".into()));
        }
        self.call(DELETE_OBJECT, &[handle, 0], None).await?;
        Ok(())
    }
    pub async fn protect(&mut self, handle: u32, protected: bool) -> Result<()> {
        self.call(SET_OBJECT_PROTECTION, &[handle, protected.into()], None)
            .await?;
        Ok(())
    }
    pub async fn property(&mut self, code: u16) -> Result<Property> {
        let p = Property::parse(
            &self
                .call(GET_DEVICE_PROP_DESC, &[code.into()], None)
                .await?
                .data,
        )?;
        if p.code != code {
            return Err(Error::Protocol("wrong property descriptor".into()));
        }
        Ok(p)
    }
    pub async fn value(&mut self, code: u16, ty: DataType) -> Result<Value> {
        ty.decode(
            &self
                .call(GET_DEVICE_PROP_VALUE, &[code.into()], None)
                .await?
                .data,
        )
    }
    pub async fn set_property(&mut self, descriptor: &Property, value: &Value) -> Result<()> {
        if !descriptor.accepts(value) {
            return Err(Error::Protocol(format!(
                "invalid or read-only property {:#06x}",
                descriptor.code
            )));
        }
        self.call(
            SET_DEVICE_PROP_VALUE,
            &[descriptor.code.into()],
            Some(&value.encode()?),
        )
        .await?;
        Ok(())
    }
    pub async fn object_properties(&mut self, format: u16) -> Result<Vec<u16>> {
        Reader::new(
            &self
                .call(GET_OBJECT_PROPS_SUPPORTED, &[format.into()], None)
                .await?
                .data,
        )
        .u16_array()
    }
    pub async fn object_property(&mut self, format: u16, code: u16) -> Result<ObjectProperty> {
        let p = ObjectProperty::parse(
            &self
                .call(GET_OBJECT_PROP_DESC, &[code.into(), format.into()], None)
                .await?
                .data,
        )?;
        if p.code != code {
            return Err(Error::Protocol("wrong object property descriptor".into()));
        }
        Ok(p)
    }
    pub async fn object_value(&mut self, handle: u32, code: u16, ty: DataType) -> Result<Value> {
        ty.decode(
            &self
                .call(GET_OBJECT_PROP_VALUE, &[handle, code.into()], None)
                .await?
                .data,
        )
    }
    pub async fn set_object_value(
        &mut self,
        handle: u32,
        p: &ObjectProperty,
        value: &Value,
    ) -> Result<()> {
        if !p.writable || value.data_type() != p.data_type || !p.form.contains(value) {
            return Err(Error::Protocol(
                "object property rejected by descriptor".into(),
            ));
        }
        self.call(
            SET_OBJECT_PROP_VALUE,
            &[handle, p.code.into()],
            Some(&value.encode()?),
        )
        .await?;
        Ok(())
    }
    pub async fn capture(&mut self, storage: u32, format: u16) -> Result<()> {
        self.call(INITIATE_CAPTURE, &[storage, format.into()], None)
            .await?;
        Ok(())
    }
    pub async fn open_capture(&mut self, storage: u32, format: u16) -> Result<u32> {
        let id = self.next_transaction();
        self.call(INITIATE_OPEN_CAPTURE, &[storage, format.into()], None)
            .await?;
        Ok(id)
    }
    pub async fn stop_capture(&mut self, id: u32) -> Result<()> {
        self.call(TERMINATE_OPEN_CAPTURE, &[id], None).await?;
        Ok(())
    }
}
